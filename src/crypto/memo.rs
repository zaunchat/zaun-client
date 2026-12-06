//! A value worked out once from the fields beside it and kept in memory only, such as a public key or a DH secret that costs a curve multiplication each time.
use std::sync::OnceLock;

/// The owner makes a new one whenever the fields it is worked out from change. It takes no
/// part in equality, `Debug` or encoding: two states that differ only in what has been
/// worked out so far are the same state.
#[derive(Clone)]
pub struct Memo<T>(OnceLock<T>);

impl<T> Default for Memo<T> {
    fn default() -> Self {
        Self(OnceLock::new())
    }
}

impl<T: Clone> Memo<T> {
    /// Already known, as when a key pair is made together.
    #[must_use]
    pub fn known(value: T) -> Self {
        Self(OnceLock::from(value))
    }

    /// The value, from `work` the first time.
    pub fn get_or<E>(&self, work: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        if let Some(v) = self.0.get() {
            return Ok(v.clone());
        }
        let v = work()?;
        Ok(self.0.get_or_init(|| v).clone())
    }
}

impl<T> PartialEq for Memo<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<T> Eq for Memo<T> {}

impl<T> std::fmt::Debug for Memo<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Memo(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::Memo;

    #[test]
    fn memo_works_a_value_out_once_and_never_makes_states_differ() {
        let m: Memo<u8> = Memo::default();
        let mut calls = 0;
        for _ in 0..3 {
            let v: Result<u8, ()> = m.get_or(|| {
                calls += 1;
                Ok(7)
            });
            assert_eq!(v, Ok(7));
        }
        assert_eq!(calls, 1);
        assert_eq!(m, Memo::known(9));
        assert_eq!(m.get_or::<()>(|| Ok(0)), Ok(7), "a copy keeps the value");
    }

    #[test]
    fn memo_keeps_nothing_after_a_failure() {
        let m: Memo<u8> = Memo::default();
        assert_eq!(m.get_or(|| Err("no")), Err("no"));
        assert_eq!(m.get_or::<()>(|| Ok(3)), Ok(3));
    }
}
