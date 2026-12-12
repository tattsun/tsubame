//! The addresses the updater may fetch from, and the redirects it may
//! follow: `https` on GitHub's two hosts, nothing else (docs/updater.md,
//! "What it contacts").

#![forbid(unsafe_code)]

/// `github.com` answers the release's addresses with a redirect to
/// `release-assets.githubusercontent.com`, where the files are.
pub const HOSTS: [&str; 2] = ["github.com", "release-assets.githubusercontent.com"];

/// The most redirects one fetch may follow.
pub const REDIRECTS: usize = 5;

/// An `https` address on port 443: the host, and the path with its query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub host: String,
    pub path: String,
}

impl Url {
    pub fn text(&self) -> String {
        format!("https://{}{}", self.host, self.path)
    }
}

/// Why an address is not followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

/// Reads an absolute `https` address, or one relative to `base` (a path
/// from the root), and checks that its host is one of [`HOSTS`].
pub fn parse(text: &str, base: Option<&Url>) -> Result<Url, Refused> {
    let refuse = |why: &str| Refused(format!("{why}: {text}"));
    if text.is_empty() || text.len() > 4096 || text.bytes().any(|b| b <= b' ' || b >= 0x7f) {
        return Err(refuse("not an address"));
    }
    // A fragment is not sent.
    let text_without_fragment = text.split('#').next().unwrap_or("");
    let (host, path) = if let Some(rest) = text_without_fragment.strip_prefix("https://") {
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        if authority.contains('@') {
            return Err(refuse("an address with a user name"));
        }
        let host = match authority.rsplit_once(':') {
            Some((host, "443")) => host,
            Some(_) => return Err(refuse("an address with another port")),
            None => authority,
        };
        let path = if path.is_empty() {
            "/".to_string()
        } else if path.starts_with('?') {
            format!("/{path}")
        } else {
            path.to_string()
        };
        (host.to_ascii_lowercase(), path)
    } else if text_without_fragment.starts_with('/') && !text_without_fragment.starts_with("//") {
        let Some(base) = base else {
            return Err(refuse("a relative address"));
        };
        (base.host.clone(), text_without_fragment.to_string())
    } else {
        return Err(refuse("not https"));
    };
    if !HOSTS.contains(&host.as_str()) {
        return Err(refuse("a host other than GitHub's"));
    }
    Ok(Url { host, path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_github_only_over_https() {
        let first = parse(crate::MANIFEST_URL, None).unwrap();
        assert_eq!(first.host, "github.com");
        assert_eq!(
            first.path,
            "/tattsun/tsubame/releases/latest/download/tsubame-update.json"
        );
        let next = parse(
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r&sig=x%2F",
            Some(&first),
        )
        .unwrap();
        assert_eq!(next.host, "release-assets.githubusercontent.com");
        assert_eq!(
            next.path,
            "/github-production-release-asset/1/2?sp=r&sig=x%2F"
        );
        assert_eq!(
            parse("/a/b?c", Some(&first)).unwrap().text(),
            "https://github.com/a/b?c"
        );
        assert_eq!(
            parse("https://GitHub.com:443", None).unwrap().text(),
            "https://github.com/"
        );
        assert_eq!(
            parse("https://github.com?x#y", None).unwrap().text(),
            "https://github.com/?x"
        );
    }

    #[test]
    fn refuses_the_rest() {
        let base = parse("https://github.com/", None).unwrap();
        for bad in [
            "http://github.com/a",
            "https://github.com.example.com/a",
            "https://example.com/a",
            "https://user@github.com/a",
            "https://github.com:8443/a",
            "//example.com/a",
            "ftp://github.com/a",
            "https://github.com/a b",
            "https://objects.githubusercontent.com/a",
            "",
            "a/b",
        ] {
            assert!(parse(bad, Some(&base)).is_err(), "{bad}");
        }
        assert!(parse("/a", None).is_err());
    }
}
