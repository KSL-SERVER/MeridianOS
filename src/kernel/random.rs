#![no_std]

// Optional single-BSP module. This is the policy and lifetime boundary;
// no cryptographic primitive is implemented here.
use core::{cell::UnsafeCell, ffi::c_void, ptr, sync::atomic::{AtomicBool, Ordering}};

// Match include/os/random.h. The HAL can only return NO_SOURCE,
// RETRY_LIMIT, SOURCE_FAULT or READY. Reject unexpected values as faults.
const STOPPED: u32 = 0;
const NO_SOURCE: u32 = 1;
const RETRY_LIMIT: u32 = 2;
const SOURCE_FAULT: u32 = 3;
const READY: u32 = 4;
const WRONG_CONTEXT: u32 = 5;
const MAX_BYTES: usize = 256;
const REQUESTS_PER_SEED: u32 = 256;

extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
    fn os_arch_seed_batch_v1(words: *mut u64, count: usize) -> u32;
    fn os_drbg_init_v1(seed: *const u64);
    fn os_drbg_reseed_v1(entropy: *const u64);
    fn os_drbg_generate_v1(out: *mut c_void, length: usize);
    fn os_drbg_clear_v1();
}

struct Service {
    status: u32,
    remaining: u32,
    // A separate comparison sample, never included in the DRBG seed.
    check: u64,
}

impl Service {
    fn clear(&mut self, status: u32) {
        unsafe {
            os_drbg_clear_v1();
            ptr::write_volatile(&mut self.check, 0);
        }
        self.status = status;
        self.remaining = 0;
    }

    fn seed(&mut self, initial: bool) {
        // One comparison word plus 32 bytes of entropy input and, at
        // instantiation only, a separate 16-byte nonce. Trust is explicit
        // at build time. Stuck/repeating samples are grounds for rejection,
        // not a means of estimating or proving the source's entropy.
        let mut words = [0u64; 7];
        let count = if initial { 7 } else { 5 };
        let result = unsafe { os_arch_seed_batch_v1(words.as_mut_ptr(), count) };
        let healthy = result == READY && words[0] != self.check
            && words.iter().take(count).enumerate().all(|(i, &word)| {
                word != 0 && word != u64::MAX && !words.iter().take(i).any(|&old| old == word)
            });
        if healthy {
            self.check = words[0];
            // SAFETY: skip only the independent comparison word. The C
            // routines consume exactly 48 or 32 bytes before returning.
            unsafe {
                let seed = words.as_ptr().add(1);
                if initial { os_drbg_init_v1(seed) } else { os_drbg_reseed_v1(seed) }
            }
            self.status = READY;
            self.remaining = REQUESTS_PER_SEED;
        } else {
            self.clear(match result {
                NO_SOURCE | RETRY_LIMIT => result,
                _ => SOURCE_FAULT,
            });
        }
        for word in &mut words {
            unsafe { ptr::write_volatile(word, 0) };
        }
    }
}

struct Provider(UnsafeCell<Service>);
// SAFETY: the only access is through serialized(), including lifecycle
// changes. The same guard protects the private C generator. No spinning.
unsafe impl Sync for Provider {}
static PROVIDER: Provider = Provider(UnsafeCell::new(Service {
    status: STOPPED, remaining: 0, check: 0,
}));
static BUSY: AtomicBool = AtomicBool::new(false);

fn serialized<T>(f: impl FnOnce(&mut Service) -> T) -> Option<T> {
    if BUSY.swap(true, Ordering::Acquire) {
        return None;
    }
    let result = f(unsafe { &mut *PROVIDER.0.get() });
    BUSY.store(false, Ordering::Release);
    Some(result)
}

#[no_mangle]
pub extern "C" fn os_random_start_v1() -> u32 {
    if !unsafe { os_scheduler_service_context_v1() } { return WRONG_CONTEXT; }
    serialized(|rng| {
        if rng.status == STOPPED { rng.seed(true); }
        rng.status
    }).unwrap_or(WRONG_CONTEXT)
}

#[no_mangle]
pub extern "C" fn os_random_stop_v1() {
    // Registry fini has no active clients and must erase the context even
    // during rollback or when a preemption guard suppresses regular use.
    serialized(|rng| rng.clear(STOPPED));
}

#[no_mangle]
pub extern "C" fn os_random_status_v1() -> u32 {
    if !unsafe { os_scheduler_service_context_v1() } { return WRONG_CONTEXT; }
    serialized(|rng| rng.status).unwrap_or(WRONG_CONTEXT)
}

#[no_mangle]
pub unsafe extern "C" fn os_random_fill_v1(out: *mut c_void, length: usize) -> bool {
    if out.is_null() || !(1..=MAX_BYTES).contains(&length)
        || (out as usize).checked_add(length).is_none() || !os_scheduler_service_context_v1() {
        return false;
    }
    serialized(|rng| {
        if rng.status != READY { return false; }
        if rng.remaining == 0 {
            rng.seed(false);
            if rng.status != READY { return false; }
        }
        // SAFETY: a trusted module client guarantees the range is writable
        // and disjoint. BearSSL generate is infallible for this request.
        os_drbg_generate_v1(out, length);
        rng.remaining -= 1;
        true
    }).unwrap_or(false)
}
