//! The disks mounted, and their room.

use std::path::{Path, PathBuf};

fn unescape(s: &str) -> String {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\")
}

/// A mounted file system worth measuring.
#[derive(Clone, Debug)]
pub struct Mount {
    /// Where to read it from (inside Flatpak maybe under /run/host/root).
    pub path: PathBuf,
    /// Where the host has it, for names and filters.
    pub host: PathBuf,
    pub fstype: String,
    pub total: u64,
    pub used: u64,
}

const REAL_FS: &[&str] = &["btrfs", "ext4", "ext3", "ext2", "xfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "fuseblk", "zfs", "bcachefs", "jfs", "reiserfs", "nilfs2"];

/// Places for system parts that live on the same disk as / anyway.
fn boring(p: &Path) -> bool {
    let s = p.to_string_lossy();
    ["/var", "/srv", "/root", "/tmp", "/opt", "/usr", "/snap", "/efi", "/boot/efi"].iter().any(|b| s == *b || s.starts_with(&format!("{b}/"))) || s.contains("/.snapshots")
}

pub fn mounts() -> Vec<Mount> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    // (device, folder of that file system shown, where, type)
    let mut all: Vec<(&str, String, PathBuf, &str)> = Vec::new();
    for l in text.lines() {
        let f: Vec<&str> = l.split(' ').collect();
        let Some(dash) = f.iter().position(|x| *x == "-") else { continue };
        let (Some(dev), Some(root), Some(mnt), Some(fstype)) = (f.get(2), f.get(3), f.get(4), f.get(dash + 1)) else { continue };
        if REAL_FS.contains(fstype) {
            all.push((dev, unescape(root), PathBuf::from(unescape(mnt)), fstype));
        }
    }
    let mut out: Vec<Mount> = Vec::new();
    for (dev, root, path, fstype) in &all {
        // A plain folder of a disk already listed, bound elsewhere (as a
        // sandbox shares /media and /mnt): not a disk of its own.
        let inner = all.iter().any(|(d, r, _, _)| d == dev && r != root && (r == "/" || root.starts_with(&format!("{}/", r.trim_end_matches('/')))));
        let Some(host) = host_path(path) else { continue };
        if inner || boring(&host) {
            continue;
        }
        // The same disk shared twice into the sandbox: the plain path wins.
        if let Some(i) = out.iter().position(|m| m.host == host) {
            if *path == host {
                out[i].path = path.clone();
            }
            continue;
        }
        let Some((total, used)) = fs_space(path) else { continue };
        out.push(Mount { path: path.clone(), host, fstype: fstype.to_string(), total, used });
    }
    out.sort_by(|a, b| a.host.cmp(&b.host));
    out
}

/// The host's path of a mount seen here; None for the sandbox's own parts
/// (the app, the runtime, its private folders).
fn host_path(p: &Path) -> Option<PathBuf> {
    if !crate::sandbox::flatpak() {
        return Some(p.to_path_buf());
    }
    if let Ok(rest) = p.strip_prefix("/run/host/root") {
        return Some(Path::new("/").join(rest));
    }
    let shared = ["/home", "/media", "/mnt", "/run/media", "/srv", "/opt"].iter().any(|d| p.starts_with(d));
    let own = p.components().any(|c| c.as_os_str() == ".var");
    (shared && !own).then(|| p.to_path_buf())
}

/// Size and bytes used of the file system holding `p`. Used counts what's
/// kept back for root too (ext4's 5%): free is what one can still write.
pub fn fs_space(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let block = s.f_frsize as u64;
    let total = s.f_blocks as u64 * block;
    let free = (s.f_bavail as u64 * block).min(total);
    (total > 0).then(|| (total, total - free))
}

