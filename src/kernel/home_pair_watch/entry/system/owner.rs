//! One-shot private handoff to the paired MRDSYS reader. The device
//! authority still owns physical exclusion; this is not a mount.
use super::{Authority, Site, SystemView};
use core::{cell::Cell, ffi::c_void, sync::atomic::{AtomicBool, Ordering}};

// Exactly one attempt in the resident kernel. No reset on failure,
// cancellation, retirement or loss of either controller.
static CLAIMED: AtomicBool = AtomicBool::new(false);

/// BSP-local revocation handle. Keeps the externally supplied inputs
/// together; publication takes no new device, approval or boot arguments.
pub struct Bootstrap<'s, A: Authority> {
    info: *const c_void,
    site: &'s Site,
    pending: Cell<Option<A>>,
    revoked: Cell<bool>,
}

/// The reader owns this object. No constructor, handle or lock escapes.
pub struct Permit<'a, A: Authority> {
    owner: A,
    revoked: &'a Cell<bool>,
}

impl<'s, A: Authority> Bootstrap<'s, A> {
    /// Reserve the only slot. Does not probe hardware or authorize I/O.
    /// Even a rejected attempt consumes its supplied authority.
    ///
    /// # Safety
    /// Resident kernel only, one instance of this library. Provide the
    /// original immutable boot_info, a Site fixed independently of device
    /// discovery, and a distinct trusted owner of the actual transports.
    /// Keep the boot record live, and all operations serialized on the
    /// same interruptible, non-reentrant BSP thread through final drop.
    pub unsafe fn reserve(info: *const c_void, site: &'s Site, owner: A) -> Option<Self> {
        if CLAIMED.swap(true, Ordering::AcqRel) || info.is_null() || !site.valid() {
            return None;
        }
        Some(Self { info, site, pending: Cell::new(Some(owner)), revoked: Cell::new(false) })
    }

    /// Publish only after ordered exclusion, fresh preflight, and full
    /// first review. Taking the approval before calling out forbids both
    /// a second publication and any retry with a replacement controller.
    pub fn publish(&self) -> Option<SystemView<'_, Permit<'_, A>>> {
        let permit = Permit { owner: self.pending.take()?, revoked: &self.revoked };
        // SAFETY: reserve binds both inputs for this entire borrow.
        // start consumes the permit and retains the locks in the reader.
        unsafe { SystemView::start(self.info, self.site, permit) }
    }

    /// Withdraw an unused approval now, or signal a published reader.
    /// A held pair remains exclusive until the reader unwinds or retires.
    pub fn revoke(&self) {
        self.revoked.set(true);
        drop(self.pending.take());
    }
}

// SAFETY: preserve A's exact guards and approval reference. This adapter
// can only deny an operation. It neither fabricates physical ownership nor
// releases a guard early. A is consumed after both guards have dropped.
unsafe impl<A: Authority> Authority for Permit<'_, A> {
    type Lock = A::Lock;

    fn approved(&self) -> Option<&Site> {
        if self.revoked.get() { return None; }
        let site = self.owner.approved()?;
        (!self.revoked.get()).then_some(site)
    }

    fn lock_system(&self) -> Option<Self::Lock> {
        if self.revoked.get() { return None; }
        self.owner.lock_system()
    }

    fn lock_home(&self) -> Option<Self::Lock> {
        if self.revoked.get() { return None; }
        self.owner.lock_home()
    }
}
