//! Explicit session provisioning. Credentials go only to Roblox and the selected app's provider.

pub struct Session {pub cookie:String}
impl std::fmt::Debug for Session {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.write_str("Session(<redacted>)")}
}
pub fn normalize(input:&str)->Result<String,String> {
    let value=input.trim().strip_prefix(".ROBLOSECURITY=").unwrap_or(input.trim()).trim_end_matches(';');
    if !(32..=16384).contains(&value.len()) || value.bytes().any(|b| !(33..=126).contains(&b) || matches!(b,b';'|b','|b'"'|b'\\')) {
        return Err("Paste the complete .ROBLOSECURITY value, without other headers".into());
    }
    Ok(value.to_owned())
}
pub fn prepare(input:&str)->Result<Session,String> {
    Ok(Session {cookie:normalize(input)?})
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn accepts_plain_or_named_values_without_legacy_format_assumptions() {
        let value="example-session-token-for-unit-tests-only";
        assert_eq!(normalize(value).unwrap(),value);
        assert_eq!(normalize(&format!(".ROBLOSECURITY={value};")).unwrap(),value);
    }
    #[test] fn rejects_header_injection_and_multiple_cookies() {
        assert!(normalize("short").is_err());
        assert!(normalize(&format!("{}\r\nInjected: value","x".repeat(50))).is_err());
        assert!(normalize(&format!("{}; Other=value","x".repeat(50))).is_err());
    }
    #[test] fn debug_never_prints_a_session_secret() {
        let s=Session {cookie:"sensitive-test-placeholder".into()};
        assert_eq!(format!("{s:?}"),"Session(<redacted>)");
    }
}
