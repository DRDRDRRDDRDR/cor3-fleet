//! 回执暂存。
//!
//! 回执先落盘再上传，服务器回 ack 后删掉本地文件。
//! 断线重连时把没被确认的回执全部补发，保证服务器最终能拿到结果。

use std::path::PathBuf;

use anyhow::Result;

pub struct Spool {
    dir: PathBuf,
}

impl Spool {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        let _ = std::fs::create_dir_all(&dir);
        Self { dir }
    }

    fn path(&self, seq: i64) -> PathBuf {
        self.dir.join(format!("{seq}.json"))
    }

    pub fn save(&self, seq: i64, body: &str) -> Result<()> {
        std::fs::write(self.path(seq), body)?;
        Ok(())
    }

    /// 未确认的回执，按序号从小到大。
    pub fn pending(&self) -> Vec<(i64, String)> {
        let mut out = vec![];
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return out;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(seq) = p
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<i64>().ok())
            else {
                continue;
            };
            if let Ok(body) = std::fs::read_to_string(&p) {
                out.push((seq, body));
            }
        }
        out.sort_by_key(|(s, _)| *s);
        out
    }

    pub fn ack(&self, seq: i64) {
        let _ = std::fs::remove_file(self.path(seq));
    }

    pub fn count(&self) -> usize {
        self.pending().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_pending_ack() {
        let dir = std::env::temp_dir().join("cor3-spool-test");
        let _ = std::fs::remove_dir_all(&dir);
        let s = Spool::new(&dir);
        s.save(2, "{\"a\":2}").unwrap();
        s.save(1, "{\"a\":1}").unwrap();
        let p = s.pending();
        assert_eq!(p.len(), 2);
        assert_eq!(s.count(), 2, "自检报的待补发数要和实际条数一致");
        assert_eq!(p[0].0, 1, "按序号排序");
        s.ack(1);
        assert_eq!(s.pending().len(), 1);
        assert_eq!(s.count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
