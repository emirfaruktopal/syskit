use std::collections::HashSet;
use std::ffi::CString;
use std::fmt;
use std::fs;
use std::io;
use std::mem::MaybeUninit;

use serde::Serialize;

use crate::format;

// Virtual and pseudo filesystems hidden unless --all is given: they hold no persistent
// data, and some (squashfs snaps, AppImages) always report 100% use.
const PSEUDO_FS: &[&str] = &[
    "autofs",
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "fuse.fuse-overlayfs",
    "fuse.gvfsd-fuse",
    "fuse.portal",
    "fusectl",
    "hugetlbfs",
    "mqueue",
    "nsfs",
    "overlay",
    "proc",
    "pstore",
    "ramfs",
    "rpc_pipefs",
    "securityfs",
    "selinuxfs",
    "squashfs",
    "sysfs",
    "tmpfs",
    "tracefs",
];

#[derive(Serialize, Debug, PartialEq)]
pub struct Mount {
    pub source: String,
    pub mount_point: String,
    pub fstype: String,
    pub options: String,
}

#[derive(Serialize)]
pub struct Filesystem {
    pub source: String,
    pub fstype: String,
    pub mount_point: String,
    pub size_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub use_percent: Option<u64>,
    pub inodes_total: u64,
    pub inodes_used: u64,
    pub inodes_free: u64,
    pub inodes_use_percent: Option<u64>,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct Mounts(Vec<Mount>);

#[derive(Serialize)]
#[serde(transparent)]
pub struct Usage(pub Vec<Filesystem>);

#[derive(Serialize)]
#[serde(transparent)]
pub struct Inodes(Vec<Filesystem>);

pub fn mounts(all: bool) -> Result<Mounts, String> {
    let mounts = read_mounts()?;
    Ok(Mounts(
        mounts
            .into_iter()
            .filter(|m| all || !is_pseudo(&m.fstype))
            .collect(),
    ))
}

pub fn usage(all: bool) -> Result<Usage, String> {
    filesystems(all).map(Usage)
}

pub fn inodes(all: bool) -> Result<Inodes, String> {
    filesystems(all).map(Inodes)
}

fn read_mounts() -> Result<Vec<Mount>, String> {
    let text = fs::read_to_string("/proc/self/mounts")
        .map_err(|e| format!("cannot read /proc/self/mounts: {e}"))?;
    parse_mounts(&text)
}

fn filesystems(all: bool) -> Result<Vec<Filesystem>, String> {
    let mut result = Vec::new();
    let mut failures = Vec::new();
    for mount in select_filesystems(read_mounts()?, all) {
        match statvfs(&mount.mount_point) {
            Ok(st) => result.push(filesystem(mount, &st)),
            // Unreadable mount points (e.g. container mounts as non-root) must not hide the rest.
            Err(e) => failures.push(format!("{}: {e}", mount.mount_point)),
        }
    }
    if let Some(first) = failures.first() {
        eprintln!(
            "syskit: warning: skipped {} mount point(s) that could not be read (first: {first})",
            failures.len()
        );
    }
    Ok(result)
}

/// Without `all`, drops pseudo filesystems and repeated sources (bind mounts, btrfs
/// subvolumes), which would only repeat the same numbers.
fn select_filesystems(mounts: Vec<Mount>, all: bool) -> Vec<Mount> {
    if all {
        return mounts;
    }
    let mut seen = HashSet::new();
    mounts
        .into_iter()
        .filter(|m| !is_pseudo(&m.fstype) && seen.insert(m.source.clone()))
        .collect()
}

fn is_pseudo(fstype: &str) -> bool {
    PSEUDO_FS.contains(&fstype)
}

fn statvfs(path: &str) -> io::Result<libc::statvfs64> {
    let c_path = CString::new(path).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut st = MaybeUninit::<libc::statvfs64>::uninit();
    // SAFETY: c_path is NUL-terminated and st points to writable memory of the right type.
    if unsafe { libc::statvfs64(c_path.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs returned 0, so it fully initialized st.
    Ok(unsafe { st.assume_init() })
}

fn filesystem(mount: Mount, st: &libc::statvfs64) -> Filesystem {
    // f_frsize is c_ulong, which is u32 on 32-bit targets.
    #[allow(clippy::unnecessary_cast)]
    let frsize = st.f_frsize as u64;
    let size = st.f_blocks * frsize;
    let used = st.f_blocks.saturating_sub(st.f_bfree) * frsize;
    let available = st.f_bavail * frsize;
    let inodes_total = st.f_files;
    let inodes_free = st.f_ffree;
    let inodes_used = inodes_total.saturating_sub(inodes_free);
    Filesystem {
        source: mount.source,
        fstype: mount.fstype,
        mount_point: mount.mount_point,
        size_bytes: size,
        used_bytes: used,
        available_bytes: available,
        use_percent: percent(used, used + available),
        inodes_total,
        inodes_used,
        inodes_free,
        inodes_use_percent: percent(inodes_used, inodes_total),
    }
}

/// Rounded up, as `df` does, so a nearly full filesystem never shows as less full.
/// `None` when the filesystem reports no capacity (e.g. btrfs has no fixed inode count).
fn percent(used: u64, total: u64) -> Option<u64> {
    (total > 0).then(|| (u128::from(used) * 100).div_ceil(u128::from(total)) as u64)
}

fn parse_mounts(text: &str) -> Result<Vec<Mount>, String> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split(' ').collect();
            match fields.as_slice() {
                [source, mount_point, fstype, options, ..] => Ok(Mount {
                    source: unescape(source),
                    mount_point: unescape(mount_point),
                    fstype: unescape(fstype),
                    options: unescape(options),
                }),
                _ => Err(format!("unexpected /proc/self/mounts line: {line}")),
            }
        })
        .collect()
}

/// The kernel writes space, tab, newline and backslash in mount fields as `\ooo` octal.
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal = bytes
            .get(i + 1..i + 4)
            .filter(|d| d.iter().all(|b| (b'0'..=b'7').contains(b)));
        match (bytes[i], octal) {
            (b'\\', Some(d)) => {
                out.push((d[0] - b'0') * 64 + (d[1] - b'0') * 8 + (d[2] - b'0'));
                i += 4;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_cell(p: Option<u64>) -> String {
    p.map_or_else(|| "-".to_string(), |p| format!("{p}%"))
}

impl fmt::Display for Mounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|m| {
                vec![
                    m.source.clone(),
                    m.mount_point.clone(),
                    m.fstype.clone(),
                    m.options.clone(),
                ]
            })
            .collect();
        f.write_str(&format::table(
            &["Source", "Mounted on", "Type", "Options"],
            &rows,
        ))
    }
}

impl fmt::Display for Usage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|fs| {
                vec![
                    fs.source.clone(),
                    fs.fstype.clone(),
                    format::bytes(fs.size_bytes),
                    format::bytes(fs.used_bytes),
                    format::bytes(fs.available_bytes),
                    percent_cell(fs.use_percent),
                    fs.mount_point.clone(),
                ]
            })
            .collect();
        let headers = [
            "Filesystem",
            "Type",
            "Size",
            "Used",
            "Avail",
            "Use%",
            "Mounted on",
        ];
        f.write_str(&format::table(&headers, &rows))
    }
}

impl fmt::Display for Inodes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|fs| {
                let count = |n: u64| {
                    if fs.inodes_total == 0 {
                        "-".to_string()
                    } else {
                        n.to_string()
                    }
                };
                vec![
                    fs.source.clone(),
                    fs.fstype.clone(),
                    count(fs.inodes_total),
                    count(fs.inodes_used),
                    count(fs.inodes_free),
                    percent_cell(fs.inodes_use_percent),
                    fs.mount_point.clone(),
                ]
            })
            .collect();
        let headers = [
            "Filesystem",
            "Type",
            "Inodes",
            "IUsed",
            "IFree",
            "IUse%",
            "Mounted on",
        ];
        f.write_str(&format::table(&headers, &rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(source: &str, mount_point: &str, fstype: &str) -> Mount {
        Mount {
            source: source.into(),
            mount_point: mount_point.into(),
            fstype: fstype.into(),
            options: "rw".into(),
        }
    }

    #[test]
    fn parses_mounts_with_escapes() {
        let text = "/dev/sda1 / ext4 rw,relatime 0 0\n\
                    //srv/share /mnt/my\\040share cifs rw 0 0\n";
        assert_eq!(
            parse_mounts(text).unwrap(),
            vec![
                Mount {
                    source: "/dev/sda1".into(),
                    mount_point: "/".into(),
                    fstype: "ext4".into(),
                    options: "rw,relatime".into(),
                },
                Mount {
                    source: "//srv/share".into(),
                    mount_point: "/mnt/my share".into(),
                    fstype: "cifs".into(),
                    options: "rw".into(),
                },
            ]
        );
    }

    #[test]
    fn rejects_malformed_mount_line() {
        assert!(parse_mounts("/dev/sda1 /\n").is_err());
    }

    #[test]
    fn unescapes_octal_sequences() {
        assert_eq!(unescape(r"a\011b\012c\134d"), "a\tb\nc\\d");
        assert_eq!(unescape(r"no\escape\9"), r"no\escape\9");
        assert_eq!(unescape(r"trailing\04"), r"trailing\04");
    }

    #[test]
    fn selection_hides_pseudo_and_duplicate_sources() {
        let mounts = vec![
            mount("/dev/nvme0n1p2", "/", "btrfs"),
            mount("proc", "/proc", "proc"),
            mount("tmpfs", "/tmp", "tmpfs"),
            mount("/dev/nvme0n1p2", "/home", "btrfs"),
            mount("/dev/nvme0n1p1", "/boot", "vfat"),
        ];
        let points = |v: Vec<Mount>| v.into_iter().map(|m| m.mount_point).collect::<Vec<_>>();
        let every = vec!["/", "/proc", "/tmp", "/home", "/boot"];
        assert_eq!(
            points(select_filesystems(mounts, false)),
            vec!["/", "/boot"]
        );
        let mounts = every.iter().map(|p| mount("x", p, "proc")).collect();
        assert_eq!(points(select_filesystems(mounts, true)), every);
    }

    #[test]
    fn percent_rounds_up_and_handles_zero() {
        assert_eq!(percent(0, 100), Some(0));
        assert_eq!(percent(1, 1000), Some(1));
        assert_eq!(percent(999, 1000), Some(100));
        assert_eq!(percent(50, 100), Some(50));
        assert_eq!(percent(0, 0), None);
        assert_eq!(percent(u64::MAX, u64::MAX), Some(100));
    }

    #[test]
    fn statvfs_reports_missing_path() {
        assert_eq!(
            statvfs("/nonexistent/syskit-test").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn inode_table_shows_dash_without_inode_limit() {
        let fs = Filesystem {
            source: "/dev/sda2".into(),
            fstype: "btrfs".into(),
            mount_point: "/".into(),
            size_bytes: 1024,
            used_bytes: 512,
            available_bytes: 512,
            use_percent: Some(50),
            inodes_total: 0,
            inodes_used: 0,
            inodes_free: 0,
            inodes_use_percent: None,
        };
        let text = Inodes(vec![fs]).to_string();
        let cells: Vec<&str> = text.lines().nth(1).unwrap().split_whitespace().collect();
        assert_eq!(cells, ["/dev/sda2", "btrfs", "-", "-", "-", "-", "/"]);
    }
}
