use super::{Decision, Observation, Step, Track};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

type Accounts = BTreeMap<String, Track>;

pub fn valid_account(account: &str) -> bool {
    (1..=64).contains(&account.len())
        && account
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u32,
    accounts: Accounts,
    checksum: String,
}

fn checksum(accounts: &Accounts) -> io::Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(accounts)?)
    ))
}

/// 单写者。锁放在独立文件上，替换快照时不会换掉锁。
pub struct Ledger {
    dir: PathBuf,
    _lock: File,
    accounts: Accounts,
}

impl Ledger {
    /// 显式初始化。已存在的目录一律保留，避免损坏后自动从零开始。
    pub fn create(path: impl AsRef<Path>) -> io::Result<Self> {
        let dir = path.as_ref();
        fs::create_dir(dir)?;
        File::create_new(dir.join("writer.lock"))?;
        let ledger = Self::lock(dir)?;
        ledger.save(&ledger.accounts)?;
        Ok(ledger)
    }

    fn lock(dir: &Path) -> io::Result<Self> {
        let dir = dir.canonicalize()?;
        let file = File::options()
            .read(true)
            .write(true)
            .open(dir.join("writer.lock"))?;
        file.try_lock()?;
        Ok(Self {
            dir,
            _lock: file,
            accounts: Accounts::new(),
        })
    }

    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let mut ledger = Self::lock(path.as_ref())?;
        let snap: Snapshot = serde_json::from_slice(&fs::read(ledger.dir.join("state.json"))?)?;
        if snap.version != 1 || snap.checksum != checksum(&snap.accounts)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid ledger version or checksum",
            ));
        }
        ledger.accounts = snap.accounts;
        Ok(ledger)
    }

    pub fn open_observer(root: &Path, account: &str) -> io::Result<Self> {
        if !valid_account(account) {
            return Err(io::Error::other("invalid route"));
        }
        let ledger = Self::open(root.join(format!("observe-{account}")))?;
        if ledger
            .accounts
            .iter()
            .any(|(id, t)| id != account || t.live || t.captured_ms.is_none())
        {
            return Err(io::Error::other("wrong observation ledger"));
        }
        Ok(ledger)
    }

    /// Fleet lanes only accept empty or single-owner live ledgers.
    pub fn open_lane(root: &Path, account: &str) -> io::Result<Self> {
        if !valid_account(account) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid account",
            ));
        }
        let ledger = Self::open(root.join(format!("account-{account}")))?;
        if ledger
            .accounts
            .iter()
            .any(|(id, t)| id != account || !t.live)
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "wrong ledger"));
        }
        Ok(ledger)
    }

    fn save(&self, accounts: &Accounts) -> io::Result<()> {
        let snapshot = Snapshot {
            version: 1,
            checksum: checksum(accounts)?,
            accounts: accounts.clone(),
        };
        // 中断遗留的临时文件从未提交。保留供排查，下一次写入使用新文件。
        let mut index = 0u64;
        let (path, mut pending) = loop {
            let path = self.dir.join(format!("state.{index}.pending"));
            match File::create_new(&path) {
                Ok(file) => break (path, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => index += 1,
                Err(e) => return Err(e),
            }
        };
        pending.write_all(&serde_json::to_vec(&snapshot)?)?;
        pending.sync_all()?;
        drop(pending);
        fs::rename(path, self.dir.join("state.json"))
    }

    pub fn ingest(&mut self, obs: &Observation) -> io::Result<Decision> {
        self.store(obs, None, None).map(|(decision, _)| decision)
    }

    pub fn next_sequence(&self, account: &str) -> io::Result<u64> {
        self.accounts
            .get(account)
            .and_then(|t| t.latest.as_ref())
            .map_or(0, |o| o.seq)
            .checked_add(1)
            .ok_or_else(|| io::Error::other("sequence exhausted"))
    }

    pub(crate) fn store(
        &mut self,
        obs: &Observation,
        captured_ms: Option<u64>,
        live_received_ms: Option<u64>,
    ) -> io::Result<(Decision, Step)> {
        if obs.seq == 0 || !valid_account(&obs.account) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected stable account id and positive sequence",
            ));
        }
        let mut next = self.accounts.clone();
        let track = next.entry(obs.account.clone()).or_default();
        if let Some(last) = &track.latest {
            if track.captured_ms.is_some() != captured_ms.is_some()
                || track.live != live_received_ms.is_some()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "use separate ledgers for live, UI replay and normalized replay",
                ));
            }
            if obs.seq > last.seq && captured_ms <= track.captured_ms && captured_ms.is_some() {
                return Ok((Decision::StaleCapture, Step::Observe));
            }
        }
        let verdict = track.advance(obs);
        if matches!(
            verdict,
            Decision::Duplicate | Decision::Stale | Decision::ConflictingSequence
        ) {
            return Ok((verdict, Step::Observe));
        }
        // Keep the previous capture time until the live pair has been checked.
        let step = if let Some(now) = live_received_ms {
            track.reconcile(obs, verdict, now)
        } else {
            Step::Observe
        };
        track.captured_ms = captured_ms;
        track.live = live_received_ms.is_some();
        self.save(&next)?;
        self.accounts = next;
        Ok((verdict, step))
    }
}
