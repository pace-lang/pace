pub mod builtins;
pub mod reassign;
pub mod ty;
pub mod typechecker;

pub use ty::Ty;
pub use typechecker::TypeChecker;
pub use typechecker::{ResolvedField, ResolvedMethod, TypeLayout, VTableEntry};

#[cfg(test)]
mod tests;
