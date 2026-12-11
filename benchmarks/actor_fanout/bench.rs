use std::sync::mpsc;
use std::thread;

fn main() {
    let mut txs = Vec::new();
    let mut handles = Vec::new();

    for _ in 0..8 {
        let (tx, rx) = mpsc::channel::<Option<(i64, i64)>>();
        txs.push(tx);
        handles.push(thread::spawn(move || {
            let mut acc: i64 = 0;
            while let Ok(Some((start, count))) = rx.recv() {
                let mut local_sum = 0;
                for i in 0..count {
                    local_sum += (start + i) % 97;
                }
                acc += local_sum;
            }
            acc
        }));
    }

    let total_tasks = 100000;
    let batch = 100;
    let mut i = 0;
    while i < total_tasks {
        let idx = ((i / batch) % 8) as usize;
        txs[idx].send(Some((i, batch))).unwrap();
        i += batch;
    }
    for tx in &txs {
        tx.send(None).unwrap();
    }

    let mut sum: i64 = 0;
    for h in handles {
        sum += h.join().unwrap();
    }
    println!("{}", sum);
}
