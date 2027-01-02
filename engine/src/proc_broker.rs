//! Starts the stats/optional bounded-reclaim broker. Commands contain no credentials.
pub fn start(exe:&str,socket:&str,uid:u32,build:u32)->Result<(),String> {
    let safe=|s:&str| s.starts_with("/data/user/0/com.monke.tool/files/") || s.starts_with("/data/data/com.monke.tool/files/");
    if uid<10000 || !safe(exe) || !safe(socket) || !exe.ends_with("/monke-proc") || !socket.ends_with("/monke-proc.sock") || [exe,socket].iter().any(|s|s.contains(['\'', '\n', '\r'])) {
        return Err("Invalid stats helper path".into());
    }
    let dest=format!("/data/local/tmp/monke_proc{build}");
    let script=format!("if ! pidof monke_proc{build} >/dev/null 2>&1; then cp '{exe}' '{dest}' && chown 0:0 '{dest}' && chmod 700 '{dest}' && (setsid '{dest}' '{socket}' {uid} </dev/null >'{dest}.log' 2>&1 &); fi; true");
    crate::device::run_on_this_device(&script).map(|_|()).map_err(|_|"Root stats helper could not start".into())
}
