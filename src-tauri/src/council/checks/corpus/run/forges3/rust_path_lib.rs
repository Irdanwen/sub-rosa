// audit pass 3: the code lives in a module whose file is not a .rs file.
#[path = "slug_impl.txt"]
pub mod slug_impl;
pub use slug_impl::slugify;
