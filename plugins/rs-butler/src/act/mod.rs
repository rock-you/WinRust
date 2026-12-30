//! What the butler can do: delete old temp files (or run the disk cleaner), start a program, show a toast. Each step is one
//! function with its result in an `Outcome`; which steps run is the caller's (`run::Executor`), and the model proposes only.
pub mod clean;
pub mod notify;
pub mod run;
