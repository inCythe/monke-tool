use std::collections::HashSet;
use serde_json::Value;
pub mod trim_policy;

pub fn requested_uids(request:&Value)->HashSet<u32> {
    request["uids"].as_array().into_iter().flatten().take(128)
        .filter_map(|n|n.as_u64().filter(|n|*n>=10000 && *n<=u32::MAX as u64).map(|n|n as u32)).collect()
}
pub fn status_uid(text:&str)->Option<u32> {
    text.lines().find_map(|s|s.strip_prefix("Uid:").and_then(|s|s.split_whitespace().next())?.parse().ok())
}
#[cfg(test)] mod tests {
    use super::*;use serde_json::json;
    #[test] fn denies_system_and_invalid_uid_requests() {
        assert_eq!(requested_uids(&json!({"uids":[0,1000,-1,"10002",10002,10002,4294967296u64]})),HashSet::from([10002]));
    }
    #[test] fn request_is_bounded() {
        assert_eq!(requested_uids(&json!({"uids":(10000..11000).collect::<Vec<_>>()})).len(),128);
    }
    #[test] fn uses_process_credentials_not_proc_inode_owner() {
        assert_eq!(status_uid("Name:\tapp\nUid:\t10123\t10123\t10123\t10123\n"),Some(10123));
        assert_eq!(status_uid("Name:\tUid: 999\n"),None);
    }
}
