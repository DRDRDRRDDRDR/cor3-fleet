//! 只读取任务栏中的地图项。可见性本身不代表解锁。
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MapReading {
    Locked,
    Unlocked,
    Incomplete,
    Missing,
    Ambiguous,
    Hidden,
    Conflicting,
}

impl MapReading {
    pub fn locked(self) -> Option<bool> {
        match self {
            Self::Locked => Some(true),
            Self::Unlocked => Some(false),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct Bar {
    count: usize,
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    name: String,
    visible: Option<bool>,
    lock_inside: Option<bool>,
    lock_nearby: Option<bool>,
    aria_disabled: Option<bool>,
    disabled_class: Option<bool>,
}

pub fn read_map(taskbar: &Value) -> MapReading {
    let parsed: Result<Bar, _> = match taskbar {
        Value::String(text) => serde_json::from_str(text),
        Value::Object(_) => Bar::deserialize(taskbar),
        _ => return MapReading::Incomplete,
    };
    let Ok(bar) = parsed else {
        return MapReading::Incomplete;
    };
    if bar.items.len() != bar.count {
        return MapReading::Incomplete;
    }
    let mut found = bar
        .items
        .iter()
        .filter(|item| item.name == "TabBarItem-NETWORK_MAP");
    let Some(item) = found.next() else {
        return MapReading::Missing;
    };
    if found.next().is_some() {
        return MapReading::Ambiguous;
    }
    let (Some(visible), Some(inside), Some(nearby), Some(aria), Some(class)) = (
        item.visible,
        item.lock_inside,
        item.lock_nearby,
        item.aria_disabled,
        item.disabled_class,
    ) else {
        return MapReading::Incomplete;
    };
    if !visible {
        return MapReading::Hidden;
    }
    // 父容器上的锁可能属于相邻图标。信号不一致时先保留未知。
    if inside != nearby || (!inside && (aria || class)) {
        return MapReading::Conflicting;
    }
    if inside {
        MapReading::Locked
    } else {
        MapReading::Unlocked
    }
}
