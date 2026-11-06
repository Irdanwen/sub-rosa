//! A folder held open for reading only (ADR-0124, addendum "an identity
//! kept by folder"): the same descriptors as [`Root`], with no method that
//! writes. The timeline reads the folder through it everywhere; its only
//! writer is the fenced root (`Store::fenced_root`), so no write of the
//! timeline can go through the person's git folder by mistake.

use std::path::Path;

use super::{Found, Kind, Read, Refusal, Root, Survey, Visit};

/// [`Root`], for reading only.
pub struct ReadRoot(Root);

impl ReadRoot {
    /// Opens `folder` itself (a folder, not a link to one).
    pub fn open(folder: &Path) -> std::io::Result<Self> {
        Root::open(folder).map(Self)
    }

    pub fn kind(&self, name: &str) -> Result<Kind, Refusal> {
        self.0.kind(name)
    }

    pub fn identity(&self, name: &str) -> Option<(u64, u64)> {
        self.0.identity(name)
    }

    pub fn stat(&self, name: &str) -> Option<Found> {
        self.0.stat(name)
    }

    pub fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        self.0.read(name, max)
    }

    pub fn read_file(&self, name: &str, max: u64) -> Result<Read, Refusal> {
        self.0.read_file(name, max)
    }

    pub fn read_link(&self, name: &str) -> Result<Option<Vec<u8>>, Refusal> {
        self.0.read_link(name)
    }

    pub fn mode(&self, name: &str) -> Result<Option<u32>, Refusal> {
        self.0.mode(name)
    }

    /// The root it reads through (for the module's own descriptor work).
    pub(super) fn root(&self) -> &Root {
        &self.0
    }

    /// The device and inode of the folder held open.
    pub fn own_identity(&self) -> Option<(u64, u64)> {
        self.0.own_identity()
    }

    /// The file `name`, read through a descriptor held on it, only when
    /// it IS `identity` (never through a link).
    pub fn read_held(&self, name: &str, identity: (u64, u64), max: u64) -> Option<Vec<u8>> {
        self.0.read_held(name, identity, max)
    }

    pub fn folder(&self, name: &str) -> Result<Option<Self>, Refusal> {
        self.0.folder(name).map(|found| found.map(Self))
    }

    pub fn entries(&self) -> std::io::Result<Vec<(String, Kind)>> {
        self.0.entries()
    }

    pub fn visit(&self, each: impl FnMut(&Found) -> Visit) -> std::io::Result<()> {
        self.0.visit(each)
    }

    pub fn survey_with(
        &self,
        skip: impl Fn(&str) -> bool,
        aside: impl Fn(&str, &str) -> bool,
        own: &[(u64, u64)],
        cap: usize,
        deadline: std::time::Instant,
    ) -> Survey {
        self.0.survey_with(skip, aside, own, cap, deadline)
    }
}
