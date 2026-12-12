//! Pictures of what a [ferris-luanti](https://github.com/ApolloX939/ferris-luanti)
//! client sees, drawn on the processor, with no graphics card.
//!
//! The pictures are made from what the client holds: the map blocks, objects
//! and definitions the server sent, and the textures and models it served, all
//! read the way Luanti reads them. Nothing here needs a window or a GPU, so a
//! bot on a server with neither can still show what it sees.
//!
//! | Module | What it does |
//! |---|---|
//! | [`scene`] | Works out the faces there are to draw from map blocks, with light |
//! | [`camera`] | Where a picture is taken from |
//! | [`picture`] | Draws a scene from a camera |
//! | [`canvas`] | Draws textured triangles into an image |
//! | [`texture`], [`image`], [`model`] | Textures made from their names, pictures, and 3D models |
//! | [`hud`], [`form`] | What goes on top of the world: crosshair, hotbar, bars, text, and forms |
//!
//! Most programs use this through `ferris_luanti::screenshot` (the
//! `screenshot` feature of the `ferris-luanti` crate).

pub mod camera;
pub mod canvas;
mod color;
pub use hud::form;
pub mod hud;
pub mod image;
pub mod model;
pub mod picture;
pub mod scene;
pub mod texture;
