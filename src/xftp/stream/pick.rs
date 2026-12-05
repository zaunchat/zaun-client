//! Which chunk a stream fetches next, and what an arrived chunk feeds: chunk 0 first (the length and header), then what reads wait for, then the chunks just past the last read, then the next one the whole-file checks need.
use super::super::error::XftpError;
use super::layout::read_front;
use super::machine::MemStream;
use super::verdict::Verdict;

impl MemStream {
    /// The chunk to fetch, and whether only the checks want it.
    pub(super) fn pick(&self) -> Option<(usize, bool)> {
        if self.front.is_none() {
            return Some((0, false));
        }
        let held = |i: &usize| self.cache.contains(*i);
        if let Some(&i) = self.wants.iter().find(|i| !held(i)) {
            return Some((i, false));
        }
        if let Some(i) = self.ahead_missing() {
            return Some((i, false));
        }
        let checks_need = self.outcome.is_none() && self.cursor < self.layout.chunks();
        (checks_need && !held(&self.cursor)).then_some((self.cursor, true))
    }

    /// The first chunk not held among the next one past the playhead and those within `ahead`
    /// bytes of it. The playhead's own chunk is a read's to ask for.
    fn ahead_missing(&self) -> Option<usize> {
        let mut budget = self.ahead;
        for i in self.playhead + 1..self.layout.chunks() {
            let span = self.layout.span(i);
            let len = span.end - span.start;
            if i > self.playhead + 1 && len > budget {
                return None;
            }
            budget = budget.saturating_sub(len);
            if !self.cache.contains(i) {
                return Some(i);
            }
        }
        None
    }

    /// A checked chunk: chunk 0 tells where the content lies, the checks take it when it is
    /// their next, and it is held for reads unless only the checks wanted it.
    pub(super) fn arrived(
        &mut self,
        chunk: usize,
        bytes: Vec<u8>,
        pass: bool,
    ) -> Result<(), XftpError> {
        if self.front.is_none() {
            let total = self.layout.total();
            let front = match read_front(&bytes, total, &self.key, &self.nonce) {
                Ok(f) => f,
                Err(e) => {
                    self.fail(&e);
                    return Err(e);
                }
            };
            let range = front.content.clone();
            self.verdict = Some(Verdict::new(&self.key, &self.nonce, total, range));
            self.front = Some(front);
            if let Err(e) = self.length_kept() {
                self.fail(&e);
                return Err(e);
            }
        }
        if chunk == self.cursor
            && let Some(v) = &mut self.verdict
        {
            v.feed(&bytes);
            self.cursor += 1;
        }
        if !pass {
            self.wants.remove(&chunk);
            self.cache.insert(chunk, bytes);
        }
        self.advance()
    }

    /// Feeds the checks every held chunk that is next in order; after the last, the verdict.
    fn advance(&mut self) -> Result<(), XftpError> {
        while self.outcome.is_none() {
            if self.cursor == self.layout.chunks() {
                let Some(v) = self.verdict.take() else {
                    return Ok(());
                };
                return match v.finish(&self.fd.digest).and_then(|c| self.kept(c)) {
                    Ok(checked) => {
                        self.outcome = Some(Ok(checked));
                        Ok(())
                    }
                    Err(e) => {
                        self.outcome = Some(Err((&e).into()));
                        self.fail(&e);
                        Err(e)
                    }
                };
            }
            let (Some(v), Some(bytes)) = (&mut self.verdict, self.cache.peek(self.cursor)) else {
                return Ok(());
            };
            v.feed(bytes);
            self.cursor += 1;
        }
        Ok(())
    }
}
