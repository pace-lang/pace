def extract_field(line: str, key: str) -> str:
    idx = line.find(key)
    if idx < 0:
        return ""
    rest = line[idx + len(key):]
    sp = rest.find(" ")
    return rest if sp < 0 else rest[:sp]

def main():
    with open("data.log", "r") as f:
        raw = f.read()
    error_count = 0
    max_latency = 0
    svc_counts = {}
    for line in raw.splitlines():
        if "LEVEL=ERROR" not in line:
            continue
        error_count += 1
        svc = extract_field(line, "service=")
        svc_counts[svc] = svc_counts.get(svc, 0) + 1
        try:
            lat = int(extract_field(line, "latency_ms="))
        except ValueError:
            lat = 0
        if lat > max_latency:
            max_latency = lat
    print(f"errors={error_count} services={len(svc_counts)} max_latency={max_latency}")

if __name__ == "__main__":
    main()
