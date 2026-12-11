import json

def main():
    with open("data_1mb.json", "r") as f:
        items = json.load(f)
    matched = 0
    lang_counts = {}
    for obj in items:
        if not isinstance(obj, dict):
            continue
        ver = float(obj.get("version", 0.0))
        if ver >= 5.0:
            matched += 1
            lang = obj.get("language") or "unknown"
            lang_counts[lang] = lang_counts.get(lang, 0) + 1
    print(json.dumps({"matched": matched, "languages": len(lang_counts)}))

if __name__ == "__main__":
    main()
