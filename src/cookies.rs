use std::path::Path;

/// Load cookies from a Netscape-format cookie file and return a `Cookie` header value.
pub fn load_cookie_header(path: impl AsRef<Path>) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let mut pairs: Vec<String> = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() >= 7 {
            pairs.push(format!("{}={}", fields[5], fields[6]));
        }
    }
    if pairs.is_empty() {
        return None;
    }
    Some(pairs.join("; "))
}

/// Parse a Netscape cookie file into a list of (name, value, domain, path) tuples.
pub fn parse_cookie_file(path: impl AsRef<Path>) -> Result<Vec<(String, String, String, String)>, String> {
    let content =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read cookie file: {}", e))?;
    let mut cookies = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() >= 7 {
            cookies.push((
                fields[5].to_string(),
                fields[6].to_string(),
                fields[0].trim_start_matches('.').to_string(),
                fields[2].to_string(),
            ));
        }
    }
    Ok(cookies)
}
