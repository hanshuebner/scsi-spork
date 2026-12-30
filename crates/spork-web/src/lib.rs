//! The web interface's logic that needs no hardware (WEB-): the JSON of
//! the status snapshot, the state generation the page waits on, and the
//! rules of the event request. The firmware fills in the data; the page
//! turns it into words (WEB-55).

#![no_std]

pub mod auth;
pub mod events;
pub mod gate;
pub mod head;
pub mod jread;
pub mod json;
pub mod net;
pub mod page;
pub mod query;
pub mod status;
pub mod status_text;
pub mod upload;
pub mod wifi;
