use std::collections::HashMap;

pub(super) struct Defaults {
    values: HashMap<u32, i64>,
}

impl Defaults {
    pub(super) fn load() -> Self {
        let values = include_str!("../../default.ini")
            .lines()
            .filter_map(control_default)
            .collect();
        Self { values }
    }

    pub(super) fn get(&self, id: u32) -> Option<i64> {
        self.values.get(&id).copied()
    }
}

fn control_default(line: &str) -> Option<(u32, i64)> {
    let mut fields = line.trim_start().trim_start_matches(';').split_whitespace();
    let _name = fields.next()?;
    let id = u32::from_str_radix(fields.next()?.strip_prefix("0x")?, 16).ok()?;
    let value = fields.find_map(|field| field.strip_prefix("default="))?;
    let value = match value.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).ok()?,
        None => value.parse().ok()?,
    };
    Some((id, value))
}
