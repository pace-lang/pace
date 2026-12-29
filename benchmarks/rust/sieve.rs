fn sieve(n: usize) -> u64 {
    let mut composite = vec![0u8; n];
    let mut p = 2usize;
    while p * p < n {
        if composite[p] == 0 {
            let mut j = p * p;
            while j < n {
                composite[j] = 1;
                j += p;
            }
        }
        p += 1;
    }
    let mut count = 0u64;
    let mut sum = 0u64;
    for i in 2..n {
        if composite[i] == 0 {
            count += 1;
            sum += i as u64;
        }
    }
    count ^ sum
}

fn main() {
    println!("{}", sieve(50_000_000));
}
