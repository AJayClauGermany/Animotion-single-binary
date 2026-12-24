//! Builds Animotion decks, and other Svelte components, into files that any site can embed.

mod assets;
pub mod bundle;
mod css;
pub mod deck;
pub mod npm;
mod patches;
mod plugin;
pub mod serve;
mod svelte;
mod tailwind;

pub use plugin::Target;
