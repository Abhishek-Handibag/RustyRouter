pub mod anthropic;
pub mod capabilities;
pub mod router;

use std::{io, pin::Pin};

use bytes::Bytes;
use futures_util::Stream;

pub type ProviderStream = Pin<Box<dyn Stream<Item = Result<Bytes, io::Error>> + Send>>;
