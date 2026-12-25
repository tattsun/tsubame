//! The addresses the updater may fetch from, and the redirects it may
//! follow: `https` on GitHub's two hosts, nothing else (docs/updater.md,
//! "What it contacts, and what it sends").

#![forbid(unsafe_code)]

/// `github.com` answers the release's addresses with a redirect to
/// `release-assets.githubusercontent.com`, where the files are.
pub const HOSTS: [&str; 2] = ["github.com", "release-assets.githubusercontent.com"];

/// The most redirects one fetch may follow.
pub const REDIRECTS: usize = 5;

/// The longest address read, and the longest followed, written out in full
/// ([`Url::text`]), in bytes.
pub const LONGEST: usize = 4096;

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
/// from the root), and checks that its host is one of [`HOSTS`]. What it
/// returns reads back as itself: [`Url::text`] is at most [`LONGEST`]
/// bytes too.
pub fn parse(text: &str, base: Option<&Url>) -> Result<Url, Refused> {
    let refuse = |why: &str| Refused(format!("{why}: {text}"));
    if text.is_empty() || text.len() > LONGEST || text.bytes().any(|b| b <= b' ' || b >= 0x7f) {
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
    let url = Url { host, path };
    // A relative address gains the scheme and host when written out, a
    // query right after the host a `/`: what fits above may not fit then.
    if url.text().len() > LONGEST {
        return Err(refuse("an address too long written out in full"));
    }
    Ok(url)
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
            "/tattsun/tsubame/releases/latest/download/tsubame-update-2.json"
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

    /// A relative address grows when it is written out in full. One within
    /// `LONGEST` whose full form is not must be refused, or what was
    /// followed would not read back.
    #[test]
    fn what_is_followed_reads_back_at_the_longest() {
        let (github, assets) = (
            "https://github.com",
            "https://release-assets.githubusercontent.com",
        );
        let on_github = parse(github, None).unwrap();
        let on_assets = parse(assets, None).unwrap();
        // `head` padded with `a` to `length` bytes.
        let padded =
            |head: &str, length: usize| head.to_string() + &"a".repeat(length - head.len());
        let fits = [
            (padded("https://github.com/", LONGEST), None),
            (padded("https://github.com:443/", LONGEST), None),
            (padded("https://github.com?", LONGEST - 1), None),
            (padded("/", LONGEST - github.len()), Some(&on_github)),
            (padded("/", LONGEST - assets.len()), Some(&on_assets)),
        ];
        for (text, base) in &fits {
            let followed = parse(text, *base).unwrap();
            let again = followed.text();
            assert!(again.len() <= LONGEST, "{}", again.len());
            assert_eq!(parse(&again, None), Ok(followed));
        }
        let too_long = [
            (padded("https://github.com?", LONGEST), None),
            (padded("/", LONGEST - github.len() + 1), Some(&on_github)),
            (padded("/", LONGEST), Some(&on_github)),
            (padded("/", LONGEST - assets.len() + 1), Some(&on_assets)),
        ];
        for (text, base) in &too_long {
            let why = parse(text, *base).unwrap_err().0;
            assert!(why.starts_with("an address too long"), "{why}");
        }
        // Such an address, found by fuzzing: 4,085 bytes, 4,103 in full.
        let input = include_str!("../../../fuzz/seeds/update_address/long-relative");
        assert_eq!(input.len(), 4085);
        assert!(parse(input, Some(&on_github)).is_err());
    }
}
