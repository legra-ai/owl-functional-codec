//! A source that fails while a document is read.

use std::{
    future::ready,
    io::{self, Cursor},
    pin::Pin,
    task::{Context, Poll},
};

use owl_structural_model::{BytesError, DocumentBytes};
use tokio::io::{AsyncRead, ReadBuf};

/// Gives `text`; the first `whole` times to its end, and then the connection
/// breaks there.
pub struct Unreliable {
    pub text: String,
    pub whole: u32,
}

impl DocumentBytes for Unreliable {
    type Reader = Connection;

    fn open(&mut self) -> impl Future<Output = Result<Connection, BytesError>> + Send {
        let breaks = self.whole == 0;
        self.whole = self.whole.saturating_sub(1);
        let text = Cursor::new(self.text.clone().into_bytes());
        ready(Ok(Connection { text, breaks }))
    }
}

pub struct Connection {
    text: Cursor<Vec<u8>>,
    breaks: bool,
}

impl AsyncRead for Connection {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buffer.filled().len();
        let read = Pin::new(&mut self.text).poll_read(context, buffer);
        if self.breaks && buffer.filled().len() == before {
            return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
        }
        read
    }
}
