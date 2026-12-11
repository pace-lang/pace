use std::collections::HashMap;
use std::fs;

fn extract_field<'a>(line: &'a str, key: &str) -> &'a str {
    if let Some(idx) = line.find(key) {
        let rest = &line[idx + key.len()..];
        rest.split(' ').next().unwrap_or("")
    } else {
        ""
    }
}

fn main() {
    let raw = fs::read_to_string("data.log").unwrap();
    let mut error_count = 0usize;
    let mut max_latency = 0i64;
    let mut svc_counts: HashMap<&str, usize> = HashMap::new();
    for line in raw.lines() {
        if !line.contains("LEVEL=ERROR") {
            continue;
        }
        error_count += 1;
        let svc = extract_field(line, "service=");
        *svc_counts.entry(svc).or_insert(0) += 1;
        let lat: i64 = extract_field(line, "latency_ms=").parse().unwrap_or(0);
        if lat > max_latency {
            max_latency = lat;
        }
    }
    println!("errors={} services={} max_latency={}", error_count, svc_counts.len(), max_latency);
}
