#[inline]
pub(super) fn check_scopes(granted_scope_opt: Option<&str>, required_scopes: &[String]) -> bool {
    if required_scopes.is_empty() {
        return true;
    }

    let Some(granted) = granted_scope_opt.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };

    for req in required_scopes {
        let req_str = req.trim();
        if !granted.split_ascii_whitespace().any(|tok| tok == req_str) {
            return false;
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_scopes() {
        assert!(check_scopes(None, &[]));
        assert!(check_scopes(Some("read write"), &[]));

        let one = vec!["read".to_string()];
        assert!(!check_scopes(None, &one));
        assert!(!check_scopes(Some(""), &one));
        assert!(!check_scopes(Some("reader bread"), &one));
        assert!(check_scopes(Some("read write"), &one));

        let both = vec!["read".to_string(), "orders:create".to_string()];
        assert!(check_scopes(Some("orders:create read profile"), &both));
        assert!(!check_scopes(Some("read profile"), &both));
    }
}
