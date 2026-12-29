fn sum_passes(values: &[i64], passes: i64) -> i64 {
    let mut sum = 0i64;
    for _ in 0..passes {
        for &v in values {
            sum += v;
        }
    }
    sum
}

fn main() {
    let n = 1_000_000usize;
    let mut values = Vec::with_capacity(n);
    for i in 0..n as i64 {
        values.push((i * 17 + 3) % 997);
    }
    println!("{}", sum_passes(&values, 500));
}
