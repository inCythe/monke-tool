//! Explicit session provisioning. Credentials go only to Roblox and the selected app's provider.
use serde_json::{Value,json};

pub struct Session {pub cookie:String,pub identity:Value}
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
pub fn verify(input:&str)->Result<Session,String> {
    let mut cookie=normalize(input)?;
    let mut response=crate::apis::agent().get("https://users.roblox.com/v1/users/authenticated")
        .header("Cookie",format!(".ROBLOSECURITY={cookie}"))
        .config().max_redirects(0).http_status_as_error(false).build().call()
        .map_err(|_|"Could not contact Roblox securely; the client login was not changed".to_string())?;
    match response.status().as_u16() {
        200=>{},401=>return Err("This session expired or is invalid".into()),403=>return Err("Roblox refused this session; use normal sign-in".into()),
        429=>return Err("Roblox rate limit; try later".into()),_=>return Err("Roblox could not validate this session".into())
    }
    for header in response.headers().get_all("set-cookie") {
        if let Ok(text)=header.to_str() {
            if let Some(value)=text.strip_prefix(".ROBLOSECURITY=").and_then(|s|s.split(';').next()) {
                if let Ok(next)=normalize(value) {cookie=next;}
            }
        }
    }
    let user:Value=response.body_mut().read_json().map_err(|_|"Invalid Roblox account response".to_string())?;
    let id=user["id"].as_u64().filter(|n|*n>0).ok_or("Roblox returned no account ID")?;
    let name=user["name"].as_str().filter(|s|!s.is_empty() && s.len()<=100).ok_or("Roblox returned no account name")?;
    let display=user["displayName"].as_str().unwrap_or(name);
    Ok(Session {cookie,identity:json!({"id":id,"name":name,"displayName":display})})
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
        let s=Session {cookie:"sensitive-test-placeholder".into(),identity:json!({})};
        assert_eq!(format!("{s:?}"),"Session(<redacted>)");
    }
}
