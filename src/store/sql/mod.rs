//! The SQLite backend: the store as a file, through rusqlite.

mod checkpoint;
mod db;
mod dump;
mod group;
mod migrate;
mod rows;

pub(super) use db::Db;
