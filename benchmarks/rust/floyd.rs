fn shorten(d: &mut [i64], n: usize) {
    for k in 0..n {
        for i in 0..n {
            let first = d[i * n + k];
            for j in 0..n {
                let through = first + d[k * n + j];
                if through < d[i * n + j] {
                    d[i * n + j] = through;
                }
            }
        }
    }
}

fn main() {
    let n = 700usize;
    let total_cells = n * n;
    let mut d = Vec::with_capacity(total_cells);
    let mut state = 42i64;
    for _ in 0..total_cells {
        state = (state.wrapping_mul(1103515245).wrapping_add(12345)) & 2147483647;
        d.push(state % 10000 + 1);
    }
    for i in 0..n {
        d[i * n + i] = 0;
    }
    shorten(&mut d, n);
    let total: i64 = d.iter().sum();
    println!("{}", total);
}
