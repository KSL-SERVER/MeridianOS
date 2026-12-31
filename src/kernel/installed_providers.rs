// Independent, kernel-resident prerequisites of the installed service
// group. Neither these tables nor their leases cross the process gate.
use super::*;

#[repr(C)]
#[derive(Clone, Copy)]
struct Hooks<T> {
    bind: Option<unsafe extern "C" fn(*const T, u64, *const Identity) -> bool>,
    current: Option<unsafe extern "C" fn(*const T, u64, *const Identity) -> bool>,
    detach: Option<unsafe extern "C" fn(*const T, u64, *const Identity)>,
    release: Option<unsafe extern "C" fn(*const T, u64)>,
}
impl<T> Hooks<T> {
    fn complete(&self) -> bool {
        self.bind.is_some() && self.current.is_some() && self.detach.is_some() && self.release.is_some()
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Terminal {
    version: u32, size: u32,
    hold: Option<unsafe extern "C" fn(*const Identity, u64, u64, u64, u64, u64) -> u64>,
    hooks: Hooks<Identity>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Scope {
    init: Identity, root: u64, home: u64, terminal: u64,
    input: u64, output: u64, error: u64, logind: Digest, shell: Digest,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Credentials {
    version: u32, size: u32,
    reserve: Option<unsafe extern "C" fn(*const Scope) -> u64>,
    hooks: Hooks<Scope>,
}
const _: () = assert!(size_of::<Scope>() == 208 && size_of::<Credentials>() == 48 &&
                      size_of::<Terminal>() == 48);

/// # Safety
/// Register only permanent kernel providers, never loaded function
/// pointers or a process. Both tables freeze when registration starts.
#[no_mangle]
pub unsafe extern "C" fn os_process_boot_terminal_v1(t: Terminal) -> bool {
    if t.version != 1 || t.size as usize != size_of::<Terminal>() ||
        t.hold.is_none() || !t.hooks.complete() || !os_installed_init_source_open_v1() {
        return false;
    }
    console(false, |b| {
        if b.frozen || b.terminal.is_some() { return false; }
        b.terminal = Some(t);
        true
    })
}

/// # Safety
/// Only a protected authentication, session and revocation provider
/// bound to the matching installed logind runtime may register here.
#[no_mangle]
pub unsafe extern "C" fn os_process_boot_credentials_v1(c: Credentials) -> bool {
    if c.version != 1 || c.size as usize != size_of::<Credentials>() ||
        c.reserve.is_none() || !c.hooks.complete() || !os_installed_init_source_open_v1() {
        return false;
    }
    console(false, |b| {
        if b.frozen || b.credentials.is_some() { return false; }
        b.credentials = Some(c);
        true
    })
}

// A file preflight is not sufficient. Recheck the actual ready group
// outside the console borrow: the ledger itself calls the terminal and
// credential owners. Neither a submitted request nor a seed grants READY.
#[cfg(os_installed_login_random)]
#[no_mangle]
pub extern "C" fn os_process_boot_login_live_v1(init: Option<&Identity>, worker: Option<&Identity>,
                                                 terminal: u64) -> bool {
    let (Some(init), Some(worker)) = (init, worker) else { return false; };
    let Some(mut guard) = Guard::enter() else { return false; };
    if !guard.supervisor || terminal == 0 ||
       !unsafe { os_installed_storage_committed_v1(init.epoch) } { return false; }
    let Some(l) = ready_login(guard.store()) else { return false; };
    if *init != l.init || *worker != l.worker { return false; }
    access(false, |b| {
        if !b.installed || b.status != READY || !b.job(2).is_some_and(|j|
            j.committed && j.grant.init == l.init && j.grant.worker == l.worker) { return false; }
        b.group.as_ref().is_some_and(|g| {
            let s = &g.security.scope;
            s.terminal == terminal && s.root == l.root && s.home == l.home &&
                s.input == l.input && s.output == l.output && s.error == l.error
        })
    })
}

// Terminal and credential owners are separate: a hold alone cannot
// authenticate. Drop rolls back even during partial startup; the last
// user of a logind binding is detached before its terminal is released.
pub(super) struct Security {
    scope: Scope, tty: Hooks<Identity>, credentials: Option<(Hooks<Scope>, u64)>,
    bound: Option<Identity>,
}

impl Security {
    pub(super) fn acquire(book: &Book, init: Identity, root: u64, home: u64, slots: &Slots)
            -> Result<Self,u32> {
        let t = book.terminal.ok_or(NO_CONSOLE)?;
        let [input, output, error, ..] = slots.objects;
        let terminal = unsafe { t.hold.ok_or(NO_CONSOLE)?(&init,root,home,input,output,error) };
        if terminal == 0 { return Err(NO_CONSOLE); }
        let scope = Scope { init, root, home, terminal, input, output, error,
                            logind: Digest(PINS[3].1), shell: Digest(PINS[0].1) };
        let mut s = Self { scope, tty: t.hooks, credentials: None, bound: None };
        if !s.connected() { return Err(NO_CONSOLE); }
        let c = book.credentials.ok_or(NO_CREDENTIALS)?;
        let key = unsafe { c.reserve.ok_or(NO_CREDENTIALS)?(&s.scope) };
        if key == 0 { return Err(NO_CREDENTIALS); }
        s.credentials = Some((c.hooks,key));
        if !s.current() { return Err(NO_CREDENTIALS); }
        Ok(s)
    }

    // The protected terminal number and credential lease are private.
    // Assign a separate, non-recycled correlation number for logind.
    #[cfg(all(os_installed_login_files, os_native_streams))]
    pub(super) fn label(&self, book: &mut Book) -> Option<u64> {
        let key = self.credentials?.1;
        for _ in 0..3 {
            let id = book.next()?;
            if id != self.scope.terminal && id != key { return Some(id); }
        }
        None
    }

    fn worker(&self) -> *const Identity {
        self.bound.as_ref().map_or(ptr::null(),ptr::from_ref)
    }
    fn connected(&self) -> bool {
        self.tty.current.is_some_and(|f| unsafe { f(&self.scope.init,self.scope.terminal,self.worker()) })
    }

    pub(super) fn current(&self) -> bool {
        let Some((c,key)) = self.credentials else { return false; };
        let s = &self.scope;
        let m = unsafe { os_installed_storage_mounts_v1(s.init.epoch) };
        m.root == s.root && m.home == s.home && self.connected() &&
            c.current.is_some_and(|f| unsafe { f(s,key,self.worker()) })
    }

    pub(super) fn bind(&mut self, w: Identity) -> bool {
        let Some((c,key)) = self.credentials else { return false; };
        let s = &self.scope;
        if self.bound.is_some() || w.digest != s.logind ||
           !self.tty.bind.is_some_and(|f| unsafe { f(&s.init,s.terminal,&w) }) { return false; }
        if !c.bind.is_some_and(|f| unsafe { f(s,key,&w) }) {
            let Some(detach) = self.tty.detach else { invariant(); };
            unsafe { detach(&s.init,s.terminal,&w); }
            return false;
        }
        self.bound = Some(w);
        // The caller now revalidates via Book::current. A stale binding
        // is a group revocation, not an ordinary refusal to bind.
        true
    }

    // A provider may legitimately be current with no worker before
    // bind or after detach. That is never a binding for a login job.
    pub(super) fn covers(&self, grant: &Grant) -> bool {
        let s = &self.scope;
        self.bound.as_ref() == Some(&grant.worker) && grant.init == s.init &&
            grant.worker.digest == s.logind && grant.objects.input == s.input &&
            grant.objects.output == s.output && grant.objects.error == s.error
    }

    #[cfg(os_installed_verifier)]
    pub(super) fn keys(&self) -> Option<(u64,u64)> {
        Some((self.scope.terminal,self.credentials?.1))
    }

    pub(super) fn detach(&mut self) {
        let Some(w) = self.bound.take() else { return; };
        let Some((c,key)) = self.credentials else { invariant(); };
        let (Some(cancel),Some(detach)) = (c.detach,self.tty.detach) else { invariant(); };
        let s = &self.scope;
        unsafe { cancel(s,key,&w); detach(&s.init,s.terminal,&w); }
    }
}

impl Drop for Security {
    fn drop(&mut self) {
        self.detach();
        let s = &self.scope;
        if let Some((c,key)) = self.credentials.take() {
            let Some(release) = c.release else { invariant(); };
            unsafe { release(s,key); }
        }
        let Some(release) = self.tty.release else { invariant(); };
        unsafe { release(&s.init,s.terminal); }
    }
}
