//! What a terminal's shell is doing: its current folder and the program in the foreground.
//! On macOS these are direct system calls, so nothing is spawned (the Electron version ran `lsof`).

use std::path::PathBuf;

#[cfg(target_os = "macos")]
pub fn cwd(pid: u32) -> Option<PathBuf> {
    use std::ffi::CStr;
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    let n = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDVNODEPATHINFO, 0, &mut info as *mut _ as *mut libc::c_void, size) };
    if n != size {
        return None;
    }
    let raw = unsafe { CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr() as *const libc::c_char) };
    let path = PathBuf::from(raw.to_string_lossy().into_owned());
    path.is_absolute().then_some(path)
}

#[cfg(not(target_os = "macos"))]
pub fn cwd(pid: u32) -> Option<PathBuf> {
    // Linux; Windows terminals report their folder through the shell instead (OSC 7).
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// The process group in the foreground of the terminal whose controlling side is `fd`.
#[cfg(unix)]
pub fn foreground_group(fd: std::os::fd::RawFd) -> Option<u32> {
    let pgrp = unsafe { libc::tcgetpgrp(fd) };
    (pgrp > 0).then_some(pgrp as u32)
}

/// The names of the programs in a process group.
#[cfg(target_os = "macos")]
pub fn group_names(group: u32) -> Vec<String> {
    // More than a group at a terminal holds; what doesn't fit is left out.
    let mut pids = [0 as libc::pid_t; 256];
    let n = unsafe { libc::proc_listpgrppids(group as i32, pids.as_mut_ptr() as *mut libc::c_void, std::mem::size_of_val(&pids) as i32) };
    pids.iter().take(n.max(0) as usize).filter(|pid| **pid > 0).filter_map(|pid| process_name(*pid as u32)).collect()
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn group_names(group: u32) -> Vec<String> {
    process_name(group).into_iter().collect()
}

#[cfg(target_os = "macos")]
pub fn process_name(pid: u32) -> Option<String> {
    let mut buf = [0u8; 256];
    let n = unsafe { libc::proc_name(pid as i32, buf.as_mut_ptr() as *mut libc::c_void, buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn process_name(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|s| s.trim().to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_own_folder() {
        let me = std::process::id();
        assert_eq!(super::cwd(me), std::env::current_dir().ok());
        assert!(super::process_name(me).is_some());
    }

    #[test]
    fn reads_the_programs_in_a_group() {
        use std::os::unix::process::CommandExt;
        let mut script = std::process::Command::new("/bin/sh").args(["-c", "sleep 30; true"]).process_group(0).spawn().unwrap();
        // The script starts its program a moment after it starts itself.
        let names = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            Some(super::group_names(script.id())).filter(|n| n.iter().any(|n| n == "sleep"))
        });
        unsafe { libc::killpg(script.id() as i32, libc::SIGKILL) };
        script.wait().unwrap();
        assert!(names.is_some_and(|n| n.len() == 2), "the shell and what it runs");
    }
}
