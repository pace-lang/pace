fn main() {
    let n = 1_000_000i64;
    let mut total = 0i64;
    for round in 0..500i64 {
        let mut values = Vec::with_capacity(n as usize);
        for i in 0..n {
            values.push((i * 17 + round) % 997);
        }
        let mut sum = 0i64;
        for &v in &values {
            sum += v;
        }
        total += sum;
    }
    println!("{}", total);
}
