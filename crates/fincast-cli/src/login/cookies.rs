//! Cookies as fincast passes them from a browser to yt-dlp.

use std::io::Write;
use std::path::Path;

use anyhow::Context;

/// One cookie read from a browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    /// Host the cookie belongs to; a leading dot means subdomains too.
    pub domain: String,
    pub path: String,
    pub name: String,
    pub value: String,
    pub secure: bool,
    pub http_only: bool,
    /// Expiry as Unix seconds; 0 for a cookie that ends with the browser session.
    pub expires: i64,
}

impl Cookie {
    /// Whether the cookie belongs to `domain` or one of its subdomains.
    pub fn belongs_to(&self, domain: &str) -> bool {
        let host = self.domain.trim_start_matches('.').to_ascii_lowercase();
        let domain = domain.trim_start_matches('.').to_ascii_lowercase();
        host == domain || host.ends_with(&format!(".{domain}"))
    }
}

/// Keeps only the cookies of the given domains.
pub fn only_domains(cookies: Vec<Cookie>, domains: &[String]) -> Vec<Cookie> {
    cookies
        .into_iter()
        .filter(|cookie| domains.iter().any(|domain| cookie.belongs_to(domain)))
        .collect()
}

fn flag(value: bool) -> &'static str {
    if value { "TRUE" } else { "FALSE" }
}

/// The cookies in Netscape `cookies.txt` format, which yt-dlp reads.
pub fn to_netscape(cookies: &[Cookie]) -> String {
    let mut text = String::from(
        "# Netscape HTTP Cookie File\n# Written by `fincast login`. This is a login: keep it private.\n\n",
    );
    for cookie in cookies {
        // Tabs and line breaks would break the format; no real cookie has them.
        let clean = |field: &str| field.replace(['\t', '\r', '\n'], "");
        if cookie.http_only {
            text.push_str("#HttpOnly_");
        }
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            clean(&cookie.domain),
            flag(cookie.domain.starts_with('.')),
            clean(&cookie.path),
            flag(cookie.secure),
            cookie.expires.max(0),
            clean(&cookie.name),
            clean(&cookie.value),
        ));
    }
    text
}

/// Writes `content` to `path`, readable and writable by the owner only.
pub fn write_private(path: &Path, content: &str) -> anyhow::Result<()> {
    // Replace rather than reuse an existing file, so the mode below always applies.
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).with_context(|| format!("could not replace {}", path.display()));
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .with_context(|| format!("could not write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(domain: &str, name: &str) -> Cookie {
        Cookie {
            domain: domain.to_owned(),
            path: "/".to_owned(),
            name: name.to_owned(),
            value: "v".to_owned(),
            secure: true,
            http_only: false,
            expires: 1_900_000_000,
        }
    }

    #[test]
    fn domain_matching_covers_subdomains_only() {
        assert!(cookie(".youtube.com", "a").belongs_to("youtube.com"));
        assert!(cookie("www.youtube.com", "a").belongs_to("youtube.com"));
        assert!(cookie("YouTube.com", "a").belongs_to("youtube.com"));
        assert!(!cookie(".google.com", "a").belongs_to("youtube.com"));
        assert!(!cookie(".notyoutube.com", "a").belongs_to("youtube.com"));
        assert!(!cookie(".youtube.com.evil.example", "a").belongs_to("youtube.com"));
    }

    #[test]
    fn filters_by_domain() {
        let kept = only_domains(
            vec![cookie(".youtube.com", "a"), cookie(".google.com", "b")],
            &["youtube.com".to_owned()],
        );
        assert_eq!(kept, [cookie(".youtube.com", "a")]);
    }

    #[test]
    fn writes_the_netscape_format() {
        let mut http_only = cookie("www.linkedin.com", "li_at");
        http_only.http_only = true;
        http_only.secure = false;
        http_only.expires = 0;
        http_only.value = "a\tb\nc".to_owned();
        let text = to_netscape(&[cookie(".youtube.com", "SAPISID"), http_only]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "# Netscape HTTP Cookie File");
        assert_eq!(
            lines[3],
            ".youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tv"
        );
        assert_eq!(
            lines[4],
            "#HttpOnly_www.linkedin.com\tFALSE\t/\tFALSE\t0\tli_at\tabc"
        );
    }

    #[test]
    #[cfg(unix)]
    fn private_files_are_owner_only_even_when_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("login.txt");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
