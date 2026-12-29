fn lcg(count: i64, seed: i64) -> i64 {
    let mut n = count;
    let mut state = seed;
    while n > 0 {
        state = (state.wrapping_mul(1103515245).wrapping_add(12345)) & 2147483647;
        n -= 1;
    }
    state
}

fn main() {
    println!("{}", lcg(50_000_000, 42));
}
