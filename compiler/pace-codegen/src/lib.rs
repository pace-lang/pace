pub mod c_backend;

pub use c_backend::{CGenerator, GeneratedProgram, GeneratedUnit};

#[cfg(test)]
mod tests;
