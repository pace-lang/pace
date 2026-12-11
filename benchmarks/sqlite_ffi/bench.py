import sqlite3

def main():
    conn = sqlite3.connect(":memory:")
    cur = conn.cursor()
    cur.execute("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, score INTEGER)")
    cur.execute("BEGIN")
    for i in range(10000):
        cur.execute(
            "INSERT INTO items (id, name, score) VALUES (?, ?, ?)",
            (i, f"item_{i}", (i * 37) % 1000),
        )
    conn.commit()
    cnt, total = cur.execute(
        "SELECT COUNT(*), SUM(score) FROM items WHERE score >= 500"
    ).fetchone()
    conn.close()
    print(f"count={cnt} sum={total}")

if __name__ == "__main__":
    main()
