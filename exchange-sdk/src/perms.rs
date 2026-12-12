//! Who may read the SDK's files. Secrets, the database and its folder are made private to
//! the user the service runs as (Unix 0600/0700; on Windows an ACL for that user only, set
//! with `icacls`), and the service warns at start about any that others can read.

use anyhow::{Result, ensure};
use std::path::Path;

/// Makes `path` accessible to the current user only.
pub fn restrict(path: &Path, dir: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if dir { 0o700 } else { 0o600 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
        Ok(())
    }
    #[cfg(windows)]
    {
        let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
            (Ok(d), Ok(u)) if !d.is_empty() => format!("{d}\\{u}"),
            (_, Ok(u)) => u,
            _ => anyhow::bail!(
                "cannot tell the current user to restrict {}",
                path.display()
            ),
        };
        let grant = if dir {
            format!("{user}:(OI)(CI)F")
        } else {
            format!("{user}:F")
        };
        let out = std::process::Command::new("icacls")
            .arg(path)
            .args(["/inheritance:r", "/grant:r", &grant])
            .output()?;
        ensure!(
            out.status.success(),
            "icacls could not restrict {}",
            path.display()
        );
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, dir);
        Ok(())
    }
}

/// Groups that mean "other people" in an `icacls` listing.
const BROAD: &[&str] = &[
    "Everyone:",
    "BUILTIN\\Users:",
    "NT AUTHORITY\\Authenticated Users:",
    "NT AUTHORITY\\INTERACTIVE:",
];

/// The broad groups an `icacls` listing grants access to.
pub fn broad_principals(icacls: &str) -> Vec<&'static str> {
    BROAD
        .iter()
        .filter(|p| icacls.lines().any(|l| l.contains(*p)))
        .map(|p| p.trim_end_matches(':'))
        .collect()
}

/// Why others can read `path`, if they can (`None` also when it cannot be told).
pub fn readable_by_others(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let m = std::fs::metadata(path).ok()?.permissions().mode();
        (m & 0o077 != 0).then(|| format!("mode {:o}", m & 0o777))
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("icacls")
            .arg(path)
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let b = broad_principals(&text);
        (!b.is_empty()).then(|| format!("granted to {}", b.join(", ")))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        None
    }
}

/// Logs a warning for each of `paths` (with what it is) that others can read.
pub fn warn_if_readable(paths: &[(&str, &Path)]) {
    for (what, p) in paths {
        if let Some(why) = readable_by_others(p) {
            tracing::warn!(
                "{what} {} can be read by other users ({why}); restrict it to the service's user",
                p.display()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icacls_listing() {
        let open =
            "C:\\x\\f NT AUTHORITY\\SYSTEM:(I)(F)\n    BUILTIN\\Users:(I)(RX)\n    Everyone:(R)\n";
        assert_eq!(broad_principals(open), ["Everyone", "BUILTIN\\Users"]);
        let private = "C:\\x\\f HOST\\alice:(F)\n\nSuccessfully processed 1 files";
        assert!(broad_principals(private).is_empty());
    }

    #[test]
    fn restricted_files_are_private() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("secret");
        std::fs::write(&f, "x").unwrap();
        restrict(&f, false).unwrap();
        assert_eq!(readable_by_others(&f), None);
        let sub = d.path().join("data");
        std::fs::create_dir(&sub).unwrap();
        restrict(&sub, true).unwrap();
        assert_eq!(readable_by_others(&sub), None);
        std::fs::write(sub.join("inside"), "y").unwrap();
        assert_eq!(
            readable_by_others(&sub.join("inside")),
            None,
            "inherits the folder's ACL"
        );
    }
}
