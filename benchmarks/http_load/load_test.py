import concurrent.futures
import os
import subprocess
import sys
import time
import urllib.request

def wait_ready(port):
    url = f"http://127.0.0.1:{port}/json"
    for _ in range(100):
        try:
            with urllib.request.urlopen(url, timeout=0.2) as r:
                if r.status == 200:
                    return True
        except Exception:
            time.sleep(0.02)
    return False

def main():
    bin_path = sys.argv[1]
    port = int(sys.argv[2])
    env = os.environ.copy()
    env["PORT"] = str(port)
    proc = subprocess.Popen(
        [bin_path],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        if not wait_ready(port):
            sys.exit(1)
        url = f"http://127.0.0.1:{port}/json"
        def one_req(_):
            with urllib.request.urlopen(url, timeout=5.0) as r:
                return len(r.read())
        with concurrent.futures.ThreadPoolExecutor(max_workers=16) as pool:
            results = list(pool.map(one_req, range(400)))
        if len(results) != 400 or any(n == 0 for n in results):
            sys.exit(1)
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()

if __name__ == "__main__":
    main()
