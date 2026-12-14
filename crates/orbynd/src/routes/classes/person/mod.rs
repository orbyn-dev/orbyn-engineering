//! Every `Person` route with its transport and domain guard description.

mod part1;
mod part2;
mod part3;
mod part4;

use std::sync::LazyLock;

pub static PERSON: LazyLock<Vec<(&'static str, &'static str, &'static str)>> =
    LazyLock::new(|| all_routes().copied().collect());

pub fn all_routes() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)> {
    part1::ROWS
        .iter()
        .chain(part2::ROWS.iter())
        .chain(part3::ROWS.iter())
        .chain(part4::ROWS.iter())
}
