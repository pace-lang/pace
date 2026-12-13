use std::hint::black_box;

struct Person {
    age: i64,
    weight: i64,
}

impl Person {
    fn new(age: i64, weight: i64) -> Self {
        Self { age, weight }
    }
    fn get_value(&self) -> i64 {
        self.age + self.weight
    }
}

fn main() {
    let mut sum: i64 = 0;
    let n = black_box(1_000_000i64);
    for i in 0..n {
        let p = black_box(Person::new(i, i + 1));
        sum += p.get_value();
    }
    println!("{}", sum);
}
