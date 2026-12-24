//! A registration belongs to one enabled package revision. Dropping it closes
//! every provider it issued, including outstanding handles in background jobs.
use super::{Error, Item, Page, Provider, Result, Stream};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub struct Registration(Arc<()>);

impl Registration {
    pub fn bind(&self, provider: Arc<dyn Provider>) -> Arc<dyn Provider> {
        Arc::new(Session {
            registration: Arc::downgrade(&self.0),
            provider,
        })
    }
}

struct Session {
    registration: Weak<()>,
    provider: Arc<dyn Provider>,
}

impl Session {
    fn run<T>(&self, action: impl FnOnce(&dyn Provider) -> Result<T>) -> Result<T> {
        if !self.is_active() {
            return Err(Error::Forbidden);
        }
        let result = action(self.provider.as_ref());
        if !self.is_active() {
            return Err(Error::Forbidden);
        }
        result
    }
}

impl Provider for Session {
    fn is_active(&self) -> bool {
        self.registration.strong_count() != 0 && self.provider.is_active()
    }
    fn test(&self) -> Result<()> {
        self.run(|p| p.test())
    }
    fn list(&self, parent: &str, offset: usize, limit: usize) -> Result<Page> {
        self.run(|p| p.list(parent, offset, limit))
    }
    fn list_recursive(&self, parent: &str, offset: usize, limit: usize) -> Result<Page> {
        self.run(|p| p.list_recursive(parent, offset, limit))
    }
    fn search(&self, query: &str, offset: usize, limit: usize) -> Result<Page> {
        self.run(|p| p.search(query, offset, limit))
    }
    fn metadata(&self, id: &str) -> Result<Item> {
        self.run(|p| p.metadata(id))
    }
    fn poster(&self, id: &str) -> Result<Vec<u8>> {
        self.run(|p| p.poster(id))
    }
    fn backdrop(&self, id: &str) -> Result<Vec<u8>> {
        self.run(|p| p.backdrop(id))
    }
    fn resolve(&self, id: &str, transcode: bool) -> Result<Stream> {
        self.run(|p| p.resolve(id, transcode))
    }
    fn start(&self, id: &str, position_ms: u64) -> Result<()> {
        self.run(|p| p.start(id, position_ms))
    }
    fn progress(&self, id: &str, position_ms: u64, paused: bool) -> Result<()> {
        self.run(|p| p.progress(id, position_ms, paused))
    }
    fn stop(&self, id: &str, position_ms: u64) -> Result<()> {
        self.run(|p| p.stop(id, position_ms))
    }
    fn favorite(&self, id: &str, value: bool) -> Result<()> {
        self.run(|p| p.favorite(id, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct External;
    impl Provider for External {
        fn list(&self, _: &str, _: usize, _: usize) -> Result<Page> {
            Ok(Page::default())
        }
        fn metadata(&self, _: &str) -> Result<Item> {
            Ok(Item::default())
        }
        fn resolve(&self, _: &str, _: bool) -> Result<Stream> {
            Err(Error::Unsupported)
        }
    }
    #[test]
    fn unloading_a_provider_with_outstanding_handles_revokes_only_its_own_sessions() {
        let first = Registration::default();
        let second = Registration::default();
        let a = first.bind(Arc::new(External));
        let b = second.bind(Arc::new(External));
        assert!(a.test().is_ok());
        assert!(matches!(
            a.list_recursive("lib", 0, 1),
            Err(Error::Unsupported)
        ));
        drop(first);
        assert_eq!(a.test(), Err(Error::Forbidden));
        assert!(matches!(
            a.list_recursive("lib", 0, 1),
            Err(Error::Forbidden)
        ));
        assert!(matches!(a.resolve("id", false), Err(Error::Forbidden)));
        assert!(b.test().is_ok());
    }
}
