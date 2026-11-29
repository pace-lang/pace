pub mod branch_simp;
pub mod constant_fold;
pub mod copy_prop;
pub mod dce;
pub mod escape_analysis;
pub mod inliner;
pub mod tree_shake;

pub use branch_simp::BranchSimplifier;
pub use constant_fold::ConstantFolder;
pub use copy_prop::CopyPropagator;
pub use dce::{DceOptimizer, Devirtualizer};
pub use escape_analysis::EscapeAnalyzer;
pub use inliner::MirInliner;
pub use tree_shake::TreeShaker;
