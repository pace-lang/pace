use semver::{Comparator, Op, Version, VersionReq};

/// A unified SemVer 2.0 requirement parser supporting Cargo, npm, and Dart Pub styles:
/// - Comparators: `^3.5.0`, `~1.2.3`, `>=2.18.0`, `<=3.0.0`, `>1.0.0`, `<2.0.0`, `=1.2.3`
/// - Compound AND ranges: both space-separated (`>=2.18.0 <3.0.0`) and comma-separated (`>=2.18.0, <3.0.0`)
/// - Union OR ranges: `^1.0.0 || ^2.0.0`
/// - Wildcards: `*`, `any`, `1.x`, `1.2.x`
/// - Bare exact versions: `1.2.3` (treated as exact `=1.2.3`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionConstraint {
    raw: String,
    branches: Vec<VersionReq>,
}

impl std::fmt::Display for VersionConstraint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.raw)
    }
}

fn normalize_wildcard_and_build(word: &str) -> Result<String, String> {
    let (without_build, build_part) = match word.split_once('+') {
        Some((pre_build, build)) => {
            if build.is_empty()
                || !build
                    .split('.')
                    .all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            {
                return Err(format!("Invalid build metadata in '{}'", word));
            }
            (pre_build, Some(build))
        }
        None => (word, None),
    };
    let _ = build_part;

    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };

    if core.is_empty() {
        return Err(format!("Missing version number in '{}'", word));
    }

    let normalized_core: Vec<&str> = core
        .split('.')
        .map(|seg| match seg {
            "x" | "X" | "*" => "*",
            other => other,
        })
        .collect();

    let mut out = normalized_core.join(".");
    if let Some(p) = pre {
        if p.is_empty() {
            return Err(format!("Empty prerelease label in '{}'", word));
        }
        out.push('-');
        out.push_str(p);
    }
    Ok(out)
}

fn has_wildcard_segment(normalized_word: &str) -> bool {
    let core = normalized_word
        .split_once('-')
        .map_or(normalized_word, |(c, _)| c);
    core.split('.').any(|seg| seg == "*")
}

fn parse_operator_prefix(s: &str) -> (&'static str, &str) {
    for op in [">=", "<=", ">", "<", "=", "^", "~"] {
        if let Some(rest) = s.strip_prefix(op) {
            return (op, rest);
        }
    }
    ("", s)
}

fn tokenize_and_normalize_branch(branch: &str) -> Result<String, String> {
    let trimmed = branch.trim();
    if trimmed.is_empty() {
        return Err("Empty version constraint branch".to_string());
    }
    if trimmed == "*" || trimmed.eq_ignore_ascii_case("any") {
        return Ok("*".to_string());
    }

    let mut terms = Vec::new();
    for comma_part in trimmed.split(',') {
        let part = comma_part.trim();
        if part.is_empty() {
            return Err(format!("Trailing or empty comma separator in '{}'", branch));
        }
        let mut rest = part;
        while !rest.is_empty() {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            let (op, after_op) = parse_operator_prefix(rest);
            let after_op = after_op.trim_start();
            if after_op.is_empty() {
                return Err(format!(
                    "Missing version after operator '{}' in '{}'",
                    op, branch
                ));
            }
            let word_len = after_op
                .find(|c: char| {
                    c.is_ascii_whitespace() || matches!(c, '>' | '<' | '=' | '^' | '~')
                })
                .unwrap_or(after_op.len());
            let raw_word = &after_op[..word_len];
            if raw_word.is_empty() {
                return Err(format!(
                    "Unexpected operator following '{}' in '{}'",
                    op, branch
                ));
            }
            if op.is_empty() && raw_word.eq_ignore_ascii_case("any") {
                terms.push("*".to_string());
            } else {
                let clean = normalize_wildcard_and_build(raw_word)?;
                if op.is_empty() {
                    if has_wildcard_segment(&clean) {
                        terms.push(clean);
                    } else {
                        terms.push(format!("={}", clean));
                    }
                } else {
                    terms.push(format!("{}{}", op, clean));
                }
            }
            rest = &after_op[word_len..];
        }
    }

    if terms.is_empty() {
        return Err(format!("Empty version constraint '{}'", branch));
    }
    Ok(terms.join(", "))
}

fn comparator_lower_bound(c: &Comparator) -> Option<Version> {
    match c.op {
        Op::Wildcard => Some(Version::new(0, 0, 0)),
        Op::Greater => {
            let mut v = Version::new(c.major, c.minor.unwrap_or(0), c.patch.unwrap_or(0));
            v.patch = v.patch.saturating_add(1);
            Some(v)
        }
        Op::GreaterEq | Op::Caret | Op::Tilde | Op::Exact => {
            let mut v = Version::new(c.major, c.minor.unwrap_or(0), c.patch.unwrap_or(0));
            v.pre = c.pre.clone();
            Some(v)
        }
        _ => None,
    }
}

impl VersionConstraint {
    /// Parses a SemVer constraint string across Cargo, npm, and Dart Pub range styles.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Version constraint cannot be empty".to_string());
        }

        let mut branches = Vec::new();
        for branch_raw in trimmed.split("||") {
            let normalized = tokenize_and_normalize_branch(branch_raw)?;
            let req = VersionReq::parse(&normalized).map_err(|e| {
                format!("Invalid version constraint '{}': {}", trimmed, e)
            })?;
            branches.push(req);
        }

        Ok(Self {
            raw: trimmed.to_string(),
            branches,
        })
    }

    /// Returns `true` if `version` satisfies any OR-branch of this constraint.
    pub fn matches(&self, version: &Version) -> bool {
        self.branches.iter().any(|req| req.matches(version))
    }

    /// Returns `true` if any comparator explicitly allows prerelease identifiers.
    pub fn allows_prerelease(&self) -> bool {
        self.branches
            .iter()
            .any(|req| req.comparators.iter().any(|c| !c.pre.is_empty()))
    }

    /// Returns a representative minimum version that satisfies this constraint.
    pub fn minimum_version(&self) -> Version {
        self.branches
            .iter()
            .map(|req| {
                req.comparators
                    .iter()
                    .filter_map(comparator_lower_bound)
                    .max()
                    .unwrap_or_else(|| Version::new(0, 0, 0))
            })
            .min()
            .unwrap_or_else(|| Version::new(0, 0, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_caret_tilde_and_exact_bare() {
        let caret = VersionConstraint::parse("^3.5.0").unwrap();
        assert!(caret.matches(&Version::new(3, 5, 0)));
        assert!(caret.matches(&Version::new(3, 9, 4)));
        assert!(!caret.matches(&Version::new(4, 0, 0)));
        assert!(!caret.matches(&Version::new(3, 4, 9)));

        let tilde = VersionConstraint::parse("~1.2.3").unwrap();
        assert!(tilde.matches(&Version::new(1, 2, 3)));
        assert!(tilde.matches(&Version::new(1, 2, 9)));
        assert!(!tilde.matches(&Version::new(1, 3, 0)));

        // Bare versions match strictly (Dart/npm style)
        let exact = VersionConstraint::parse("1.2.3").unwrap();
        assert!(exact.matches(&Version::new(1, 2, 3)));
        assert!(!exact.matches(&Version::new(1, 2, 4)));
        assert!(!exact.matches(&Version::new(1, 3, 0)));
    }

    #[test]
    fn test_space_and_comma_ranges() {
        let space = VersionConstraint::parse(">=2.18.0 <3.0.0").unwrap();
        assert!(space.matches(&Version::new(2, 18, 0)));
        assert!(space.matches(&Version::new(2, 99, 1)));
        assert!(!space.matches(&Version::new(2, 17, 9)));
        assert!(!space.matches(&Version::new(3, 0, 0)));
        assert!(!space.matches(&Version::parse("3.0.0-alpha.1").unwrap()));

        let comma = VersionConstraint::parse(">=2.18.0, <3.0.0").unwrap();
        assert!(comma.matches(&Version::new(2, 18, 0)));
        assert!(!comma.matches(&Version::new(3, 0, 0)));

        let spaced_op = VersionConstraint::parse(">= 0.6.0 < 1.0.0").unwrap();
        assert!(spaced_op.matches(&Version::new(0, 6, 0)));
        assert!(!spaced_op.matches(&Version::new(1, 0, 0)));
    }

    #[test]
    fn test_union_or_and_wildcards() {
        let union = VersionConstraint::parse("^1.0.0 || >=2.1.0 <3.0.0").unwrap();
        assert!(union.matches(&Version::new(1, 4, 0)));
        assert!(!union.matches(&Version::new(2, 0, 5)));
        assert!(union.matches(&Version::new(2, 1, 0)));
        assert!(!union.matches(&Version::new(3, 0, 0)));

        let any_req = VersionConstraint::parse("any").unwrap();
        assert!(any_req.matches(&Version::new(0, 1, 0)));
        assert!(any_req.matches(&Version::new(9, 0, 0)));

        let x_wild = VersionConstraint::parse("1.2.x").unwrap();
        assert!(x_wild.matches(&Version::new(1, 2, 0)));
        assert!(x_wild.matches(&Version::new(1, 2, 7)));
        assert!(!x_wild.matches(&Version::new(1, 3, 0)));
    }

    #[test]
    fn test_prerelease_and_minimum_version() {
        let pre = VersionConstraint::parse("^1.2.3-alpha.1").unwrap();
        assert!(pre.allows_prerelease());
        assert!(pre.matches(&Version::parse("1.2.3-alpha.2").unwrap()));
        assert!(pre.matches(&Version::new(1, 2, 3)));
        assert!(!pre.matches(&Version::parse("2.0.0-alpha.1").unwrap()));

        let range = VersionConstraint::parse(">=2.18.0 <3.0.0").unwrap();
        assert!(!range.allows_prerelease());
        assert_eq!(range.minimum_version(), Version::new(2, 18, 0));

        let union_min = VersionConstraint::parse("^3.5.0 || >=0.6.0 <1.0.0").unwrap();
        assert_eq!(union_min.minimum_version(), Version::new(0, 6, 0));
    }

    #[test]
    fn test_rejects_malformed_constraints() {
        for bad in [
            "",
            "   ",
            "^1.0.0 ||",
            "|| ^1.0.0",
            ">=",
            ">=2.18.0 <",
            ">=1.0.0,",
            "not-a-semver",
        ] {
            assert!(
                VersionConstraint::parse(bad).is_err(),
                "Expected '{}' to be rejected",
                bad
            );
        }
    }
}
