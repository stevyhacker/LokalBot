pub const LEGACY_ENV_VAR: &str = "LOKALBOT_INFER_LEGACY";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeMode {
    Unified,
    Legacy,
}

impl RuntimeMode {
    pub fn from_env() -> Self {
        let value = std::env::var(LEGACY_ENV_VAR).ok();
        Self::from_value(value.as_deref())
    }

    pub fn from_value(value: Option<&str>) -> Self {
        match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("1" | "true" | "yes" | "on") => Self::Legacy,
            _ => Self::Unified,
        }
    }

    pub fn is_legacy(self) -> bool {
        self == Self::Legacy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_legacy_switch_values() {
        assert_eq!(RuntimeMode::from_value(None), RuntimeMode::Unified);
        assert_eq!(RuntimeMode::from_value(Some("")), RuntimeMode::Unified);
        assert_eq!(RuntimeMode::from_value(Some("0")), RuntimeMode::Unified);
        assert_eq!(RuntimeMode::from_value(Some("false")), RuntimeMode::Unified);
        assert_eq!(RuntimeMode::from_value(Some("1")), RuntimeMode::Legacy);
        assert_eq!(RuntimeMode::from_value(Some("TRUE")), RuntimeMode::Legacy);
        assert_eq!(RuntimeMode::from_value(Some(" yes ")), RuntimeMode::Legacy);
        assert!(RuntimeMode::from_value(Some("on")).is_legacy());
    }
}
