fn collatz_steps(start: i64) -> i64 {
    let mut n = start;
    let mut steps = 0;
    while n != 1 {
        if n % 2 == 0 {
            n /= 2;
        } else {
            n = n * 3 + 1;
        }
        steps += 1;
    }
    steps
}

fn main() {
    let mut total = 0i64;
    for i in 1..=1_000_000i64 {
        total += collatz_steps(i);
    }
    println!("{}", total);
}
