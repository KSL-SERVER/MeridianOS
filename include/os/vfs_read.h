#ifndef OS_VFS_READ_H
#define OS_VFS_READ_H

#include <os/module.h>
#include <os/event_set.h>
#include <os/ramfs_fd.h>

enum {
    OS_VFS_RAMFS_V1 = 1, OS_VFS_DATA_V1 = 2,
    OS_VFS_EXT4_V1 = 3, /* metadata only, not an ordinary open() selector */
    OS_VFS_OPEN_READ_V1 = 1, OS_VFS_OPEN_WRITE_V1 = 2,
    OS_VFS_PATH_MAX_V1 = 127, OS_VFS_BYTES_MAX_V1 = 1024, OS_VFS_HANDLES_MAX_V1 = 8,
    OS_VFS_DIR_HANDLES_MAX_V1 = 4, OS_VFS_DIR_ENTRIES_MAX_V1 = 32, OS_VFS_NAME_MAX_V1 = 31,
    OS_VFS_DIRENT_FILE_V1 = 1, OS_VFS_DIRENT_DIR_V1 = 2,
    OS_VFS_WRITE_CREATE_ONLY_V1 = 1, OS_VFS_WRITE_REPLACE_ONLY_V1 = 2,
    OS_VFS_WRITE_OVERWRITE_V1 = 4, OS_VFS_WRITE_APPEND_V1 = 8,
};

enum os_vfs_status_v1 {
    OS_VFS_END = 1, /* directory count exhausted or sequential RAMFS EOF */
    OS_VFS_RAMFS_UNCHANGED_V1 = 2, /* only refresh_ramfs_versioned */
    OS_VFS_OK = 0, OS_VFS_INVALID = -1, OS_VFS_READ_ONLY = -2,
    OS_VFS_UNAVAILABLE = -3, OS_VFS_NOT_FOUND = -4, OS_VFS_IS_DIR = -5,
    OS_VFS_NOT_DIR = -6, OS_VFS_IO = -7, OS_VFS_RANGE = -8,
    OS_VFS_FULL = -9, OS_VFS_STALE = -10, OS_VFS_OWNER = -11, OS_VFS_BUSY = -12,
    OS_VFS_ID_CONFLICT = -13, OS_VFS_UNSUPPORTED = -14, OS_VFS_NOT_PUBLIC = -15,
    OS_VFS_UNVERIFIED = -16, OS_VFS_MISMATCH = -17, OS_VFS_EXISTS = -18,
};

struct os_vfs_opened_v1 { uint64_t token; uint32_t size, reserved; };
struct os_vfs_watch_revision_v1 { uint64_t revision; uint32_t status, pending; };

enum {
    OS_VFS_STAT_UID_V1 = 1u, OS_VFS_STAT_GID_V1 = 2u, OS_VFS_STAT_MODE_V1 = 4u,
    OS_VFS_STAT_UNIX_V1 = OS_VFS_STAT_UID_V1 | OS_VFS_STAT_GID_V1 | OS_VFS_STAT_MODE_V1,
};
struct os_vfs_snapshot_stat_v1 {
    uint32_t size, backend; /* always returned on success */
    uint32_t supported;    /* OS_VFS_STAT_*; absent fields are zero */
    uint32_t uid, gid, mode; /* mode has no file-type bits */
};


struct os_vfs_dir_opened_v1 { uint64_t token; uint32_t count, backend; };
struct os_vfs_dir_entry_v1 {
    uint32_t kind, name_len;
    uint8_t name[OS_VFS_NAME_MAX_V1 + 1]; /* name_len bytes, trailing storage zero */
};

/* Now-observed RAMFS object and byte revision, not a live descriptor. */
struct os_ramfs_file_stamp_v1 { uint64_t identity, revision; };
struct os_ramfs_versioned_file_v1 {
    struct os_ramfs_file_stamp_v1 stamp;
    uint32_t len, reserved;
    uint8_t bytes[OS_VFS_BYTES_MAX_V1];
};

#if defined(OS_RAMFS_TIMES) && OS_RAMFS_TIMES
enum {
    OS_RAMFS_TIME_CREATED_V1 = 1u, OS_RAMFS_TIME_ACCESSED_V1 = 2u,
    OS_RAMFS_TIME_MODIFIED_V1 = 4u, OS_RAMFS_TIME_CHANGED_V1 = 8u,
};
/* Per-event support bits: zero can itself be a valid Unix epoch sample.
 * Clock period rounded up to ns, NOT wall accuracy or synchronization.
 * A missing sample clears just the affected fields. No monotonic fallback. */
struct os_ramfs_file_times_v1 {
    struct os_ramfs_file_stamp_v1 stamp;
    uint32_t len, supported;
    uint64_t resolution_ns; /* zero iff no samples are available */
    uint64_t created_ns, accessed_ns, modified_ns, changed_ns;
};
#elif defined(OS_VFS_EXT4_DATA) && OS_VFS_EXT4_DATA
struct os_ramfs_file_times_v1; /* preserve the query slot below */
#endif

struct os_ramfs_dir_fd_v1 { uint64_t generation; };
struct os_ramfs_dir_fd_opened_v1 { struct os_ramfs_dir_fd_v1 fd; uint32_t count, reserved; };
struct os_ramfs_dir_fd_read_v1 {
    int32_t status;
    uint32_t reserved;
    struct os_vfs_dir_entry_v1 entry;
};

struct os_vfs_trial_check_v1 {
    const char *path;
    const uint8_t *expected;
    uint32_t path_len, expected_len;
};
struct os_vfs_trial_request_v1 {
    uint64_t owner, previous; /* previous=0 only when no candidate is active */
    const char *partuuid;
    uint32_t partuuid_len, reserved;
    /* Two distinct absolute paths, each with a checked directory ancestor
     * and exact, nonempty expected bytes supplied by the trusted caller. */
    struct os_vfs_trial_check_v1 checks[2];
};

/* Acquire OS_MOD_VFS before using this table, and release the table reference
 * after the calls. A snapshot token is NOT a module reference. Successful
 * stop invalidates all tokens; restart never reuses them within this boot.
 *
 * Only trusted kernel callers in the serialized boot/TTY pump, not IRQs or
 * preemptible worker threads. The owner is a nonzero identity allocated by
 * the caller; do not reuse it with outstanding handles. It is a client-mixup
 * guard, not a security principal. Clients are responsible for closing all
 * their tokens. No synchronous backend callback may reenter this module.
 *
 * Select RAMFS or DATA explicitly; no fallbacks. Path: 1..127 printable
 * non-space ASCII bytes beginning with '/', not NUL-terminated. Each
 * provider resolves components and supplies the bytes of a regular file.
 * Only READ is supported; WRITE or READ|WRITE returns READ_ONLY.
 *
 * Open captures an immutable snapshot. Later write/unlink, backend stop or
 * backend I/O failure does not affect the snapshot. Read is positional,
 * clips to EOF, and accepts len <= 1024; offset > file size is RANGE.
 * With RAMFS_PAGES=1, RAMFS size may be up to 4096; use bounded reads,
 * not the size of a single transfer, to obtain a complete snapshot.
 * After the usual checks, simultaneous large RAMFS opens by the same
 * owner can pin one immutable page for the same file, revision and length.
 * Each handle remains independent. A miss can return FULL if no frame
 * is available. The final close (or VFS stop) retires the shared page.
 * NULL dst is allowed for len=0. Unless noted, outputs change only on success. Pointers
 * must address valid nonoverlapping spans and any typed output be aligned.
 */
struct os_vfs_module_v1 {
    struct os_module_iface_v1 abi;
    int32_t (*open)(uint64_t owner, uint32_t backend, uint32_t flags,
                    const char *path, uint32_t len, struct os_vfs_opened_v1 *out);
    int32_t (*read)(uint64_t owner, uint64_t token, uint64_t offset,
                    void *dst, uint32_t len, uint32_t *read);
    int32_t (*close)(uint64_t owner, uint64_t token);

    /* Optional namespace tail: check abi.size (or acquire sizeof this table).
     * In the dedicated D-029 deployment catalog, open_path/open_dir_path
     * use only the read-only installed root and its optional HOME. No
     * explicit backend or DATA mounting is available; observed media loss
     * revokes that entire namespace and invalidates its snapshot tokens.
     * In the maintenance catalog the default root is RAMFS; /mnt and /mnt/data are routing anchors, not allocated
     * directories. /mnt/data is unavailable until explicitly enabled on an
     * already-online DATA provider. It never falls back. Other names, e.g.
     * /mnt/data2, are still RAMFS. Case-sensitive route matching.
     *
     * Namespace paths require a canonical absolute spelling: no empty, "."
     * or ".." components, trailing slash except "/", or backslashes; no
     * symlinks. Lower layers enforce the existing backend name rules.
     *
     * mount_data(1) checks readiness only; it does not start the backend,
     * attach a disk, write, or create a directory. Failed enable leaves the
     * route disabled. mount_data(0) disables the route. VFS stop resets it.
     * Successful FAT32 stop also disables the route; a refused stop does
     * not. Remounting always requires another explicit enable. Routing
     * changes do not invalidate existing immutable snapshots. The route
     * never pins the backend and does not replace its health checks. */
    int32_t (*open_path)(uint64_t owner, uint32_t flags, const char *path,
                         uint32_t len, struct os_vfs_opened_v1 *out);
    int32_t (*mount_data)(uint32_t enable);

    /* Optional diagnostic tail: check abi.size and non-NULL. This selects
     * one ext4 partition by canonical 36-byte GPT PARTUUID (not FS UUID)
     * then reads a bounded public absolute file path in the ext4 profile.
     * It never consults or changes the namespace. No disk is mounted and no
     * selector/borrow is retained after open. The usual read/close apply.
     * Unlike other opens, on any error a valid out is cleared, not left as
     * the prior value. See ext4_probe.h for path/profile restrictions. */
    int32_t (*open_ext4_partuuid)(uint64_t owner, uint32_t flags,
                                  const char *key, uint32_t key_len,
                                  const char *path, uint32_t path_len,
                                  struct os_vfs_opened_v1 *out);
    /* Optional trial tail. All three members are NULL without ext4.
     * Validate both checks before replacing an active candidate. Failure
     * clears token and preserves the previous candidate. This is not a
     * mount, on-disk manifest, boot authentication or production root.
     * The cached trial entry opens only the two checked immutable files;
     * no media I/O or fallback occurs when opening either afterward.
     * Replacing/clearing invalidates the trial token, not already opened
     * snapshots. Explicit RAMFS recovery remains independent. */
    int32_t (*select_trial)(const struct os_vfs_trial_request_v1 *, uint64_t *token);
    int32_t (*open_trial)(uint64_t owner, uint64_t trial, uint32_t flags, const char *,
                          uint32_t path_len, struct os_vfs_opened_v1 *);
    int32_t (*clear_trial)(uint64_t owner, uint64_t trial);

    /* Optional independent live-disk entry. Requires the same owner and
     * active trial token; unlike open_trial it reads a NEW bounded public
     * absolute path from the selected ext4 profile, revalidating GPT
     * PARTUUID and FS UUID on every open. A valid out is cleared on error.
     * Identity or I/O failure revokes this entry for the current trial;
     * it does not revoke the cached entry or existing snapshots. The
     * UUIDs identify a logical volume, not hardware or authenticity.
     * No device reference is retained; no mount, write or fallback. */
    int32_t (*open_trial_disk)(uint64_t owner, uint64_t trial, uint32_t flags,
                               const char *path, uint32_t path_len, struct os_vfs_opened_v1 *out);
    /* Optional experimental single-root binding for trusted kernel clients.
     * Default/unbound open_path is unchanged. A bound open_path serves only
     * bounded ext4 files (no directories) from the chosen trial, clears out
     * on error and never falls through. The old /mnt/data resolution is
     * suspended and mount_data, select_trial and clear_trial are blocked.
     * Explicit backend operations and existing snapshots are unaffected.
     *
     * bind revalidates both known files before publishing a separate
     * never-reused binding token (zero on error). On media/identity
     * failure or VFS stop, the binding remains fail-closed until its
     * owner explicitly unbinds with that token, even after module restart.
     * Unbind does not revoke existing snapshots or cancel the trial. */
    int32_t (*bind_trial_root)(uint64_t owner, uint64_t trial, uint64_t *binding);
    int32_t (*unbind_trial_root)(uint64_t owner, uint64_t binding);

    /* Optional tail: immutable metadata from the open, no disk access or
     * authorization check. Holds the usual owner/token validity rules.
     * RAMFS and DATA have no Unix ownership/mode; consult supported.
     * Valid out is zeroed on any failure, including closed/stale tokens. */
    int32_t (*stat_snapshot)(uint64_t owner, uint64_t token, struct os_vfs_snapshot_stat_v1 *);

    /* Optional directory tail: separate handles, same owner/generation
     * rules. Explicit backend open bypasses the namespace. open_dir_path
     * uses the existing absolute routing but does not enumerate synthetic
     * anchors or merge mount points; root rows are backend contents, not
     * a mount table. Bound ext4 directories use the optional ext4 provider
     * and verify the bound volume on open; no fallback. Missing providers
     * leave ext4 listing unsupported. Identity/I/O errors revoke the bound
     * disk view, not existing snapshots.
     * Exceeding the snapshot bound fails with FULL and no partial handle.
     * read_dir_entry is zero-based and immutable: index == count is END;
     * greater is RANGE. Valid output records are cleared on any non-OK.
     * Entry kinds are real backend types; no simulated Unix metadata. */
    int32_t (*open_dir)(uint64_t owner, uint32_t backend, const char *, uint32_t,
                        struct os_vfs_dir_opened_v1 *);
    int32_t (*open_dir_path)(uint64_t owner, const char *, uint32_t, struct os_vfs_dir_opened_v1 *);
    int32_t (*read_dir_entry)(uint64_t owner, uint64_t token, uint32_t index, struct os_vfs_dir_entry_v1 *);
    int32_t (*close_dir)(uint64_t owner, uint64_t token);

    /* Optional trusted-kernel tail. Atomically publish the complete bytes
     * of one regular file in volatile RAMFS, by canonical absolute path
     * (existing parents, names <=31 bytes). No handle or durable write.
     * Exactly one mode: CREATE_ONLY requires a missing leaf (EXISTS for a
     * regular file), REPLACE_ONLY requires a present file. OVERWRITE creates
     * or replaces. APPEND creates or concatenates to the present bytes in
     * the same transaction, without adding delimiters. An active editor
     * reservation of this name returns BUSY. New leaves get FULL if no
     * slot remains after earlier new-file drafts reserve capacity;
     * updating an existing file needs no additional slot. The resulting
     * file may contain up to 1024 bytes. With RAMFS_PAGES=1, otherwise
     * valid updates to a larger file return RANGE, not a truncation. A staged
     * replacement may still need a free frame (FULL). NULL is allowed
     * only for len=0.
     * Validation and reservation precede publication. Earlier snapshots
     * retain their original bytes and metadata. owner is a nonzero caller
     * label, not a credential. No write is dispatched for a bound ext4
     * root or enabled DATA route (READ_ONLY), even if that backend is
     * unavailable. A disabled DATA route stays UNAVAILABLE; no fallback. */
    int32_t (*write_file_path)(uint64_t owner, uint32_t mode, const char *path, uint32_t path_len,
                               const uint8_t *bytes, uint32_t bytes_len);

    /* Optional RAMFS-only sequential descriptor tail. These are NULL
     * when cut; check the size and all three members before opening. */
    int32_t (*ramfs_fd_open)(uint64_t owner, const char *path, uint32_t len,
                              struct os_ramfs_fd_opened_v1 *out);
    struct os_ramfs_fd_read_v1 (*ramfs_fd_read)(uint64_t owner, struct os_ramfs_fd_v1 fd, uint32_t len);
    int32_t (*ramfs_fd_close)(uint64_t owner, struct os_ramfs_fd_v1 fd);

    /* Optional sequential RAMFS directory descriptors. Verify table size
     * and the three pointers; NULL when RAMFS_DIR_FDS=0. Same serialized
     * trusted owner and per-call module reference discipline as above.
     * Open takes a canonical absolute path of 1..127 printable non-space
     * ASCII bytes and an aligned, disjoint output (zero on any failure).
     * Selects only RAMFS, never looks up the active namespace. Rejects
     * /mnt, /mnt/data and /dev, including /mnt/data and /dev descendants.
     * Captures only the immediate names and coarse types; no inode or ACL.
     * Four slots shared with indexed directory snapshots, but tokens are
     * not interchangeable. No partial snapshot above the 32-entry limit.
     * Later mutations and RAMFS provider stop do not alter open snapshots.
     *
     * next accepts a payload name capacity of 0..31 bytes (no terminator
     * counted). Too short or out of range returns RANGE without advancing.
     * Returns exactly one complete entry on OK in provider snapshot order;
     * stable END at end, and a zero entry on any non-OK. Owner and generation
     * checked on every valid call. Close or VFS stop retires the descriptor;
     * no cursor reset, copy, transfer, or write. */
    int32_t (*ramfs_dir_fd_open)(uint64_t owner, const char *path, uint32_t len,
                                  struct os_ramfs_dir_fd_opened_v1 *out);
    struct os_ramfs_dir_fd_read_v1 (*ramfs_dir_fd_next)(
        uint64_t owner, struct os_ramfs_dir_fd_v1 fd, uint32_t name_capacity);
    int32_t (*ramfs_dir_fd_close)(uint64_t owner, struct os_ramfs_dir_fd_v1 fd);

    /* Optional V1 tail: verify size and all three callbacks. One explicit
     * RAMFS file path per watch, started empty. File and directory watches
     * share one global slot by default or four with RAMFS_MULTI_WATCH=1.
     * Repeating a live (set, kind, path) or binding to a full pool gives
     * BUSY. Different sets may watch the same path. Each watch uses its
     * own event source (LIMIT if its set is full), revision and ack.
     * No change to VFS read/write rights. Real owner of the supplied
     * event set, serialized trusted
     * console service for callbacks; worker may wait without a VFS lease.
     * Takes one exact canonical absolute RAMFS file path (may be missing
     * at bind). Reserved DATA and /dev paths are excluded. Committed
     * create/overwrite/replace/append via write_file_path and successful replace_ramfs_if_current notify. With
     * RAMFS_RENAME also enabled, either exact endpoint of a committed
     * rename_ramfs_noreplace or rename_ramfs_replace notifies. With
     * RAMFS_DELETE_NOTIFY enabled, remove_ramfs_if_current also notifies.
     * With RAMFS_SHELL_COMMIT, successful RAMFS Shell write and editor
     * :wq also notify for non-reserved paths, including equal-byte saves.
     * Shell touch/cp notify only for a newly created file. Shell mv/rm,
     * other writers, directory operations, ext4 and DATA do not notify.
     *
     * READABLE means re-read with a new normal RAMFS snapshot, not that
     * the file necessarily still exists. Events carry no path, contents,
     * revision or rights. Query revision before re-reading; ack only the
     * observed revision after processing. Older acknowledgements are
     * STALE and cannot clear a newer commit. Poll/wait never clears level.
     * Revision is meaningful only for the specific source/set; changes
     * may coalesce. No FIFO entries. Close of either provider or exhausted
     * revision space leaves SOURCE_CLOSED; an already retired event set
     * is silently detached. Remove the source or close the set to
     * unsubscribe; no persistent provider reference. Results OS_EVENT_*. */
    struct os_event_token_v1 (*watch_ramfs_file)(uint64_t owner, uint64_t set, const char *path, uint32_t len);
    struct os_vfs_watch_revision_v1 (*ramfs_file_revision)(uint64_t owner, uint64_t set, uint64_t source);
    uint32_t (*ack_ramfs_file)(uint64_t owner, uint64_t set, uint64_t source, uint64_t seen);

    /* Optional V1 tail: verify size and all three callbacks. Shares the
     * file watch pool and event type, but uses distinct revision/ack
     * callbacks. The canonical RAMFS directory
     * (including /) must exist at bind; missing, non-directory and reserved
     * paths return INVALID. Only creation of a regular direct child via the
     * above VFS writes or optional RAMFS_SHELL_COMMIT commands notifies for
     * writes. With RAMFS_RENAME also enabled, committed
     * rename_ramfs_noreplace or rename_ramfs_replace notifies either exact direct parent, once
     * when both endpoints share it. Existing-file writes, other parents,
     * mkdir and Shell mv/rm do not notify. With RAMFS_DELETE_NOTIFY, a
     * committed remove_ramfs_if_current notifies the direct parent once.
     * Watches a logical path, not an inode: a later direct
     * creation under the same path after recreation can notify. READABLE
     * is only a request to reopen/relist using the normal RAMFS directory
     * FD; not a promise of current existence. Other watch rules above apply. */
    struct os_event_token_v1 (*watch_ramfs_directory)(uint64_t owner, uint64_t set, const char *path, uint32_t len);
    struct os_vfs_watch_revision_v1 (*ramfs_directory_revision)(uint64_t owner, uint64_t set, uint64_t source);
    uint32_t (*ack_ramfs_directory)(uint64_t owner, uint64_t set, uint64_t source, uint64_t seen);

    /* Optional v1 tail, RAMFS_RENAME=1. Verify size and non-null pointer.
     * Trusted console service only, owns a VFS reference and supplies two
     * immutable canonical absolute ASCII paths (1..127 bytes, components
     * 1..31). Source must be a regular file, destination a missing leaf
     * under an existing RAMFS directory (can be a different RAMFS parent).
     * Neither active edit draft may be associated with these exact names.
     * Any existing target, including the source itself or a directory,
     * is never replaced. No directory-source rename, allocation or copy.
     * Reserved namespaces (/mnt, /dev, /proc, /sys, /boot, each subtree)
     * and any latched trial root are read-only, never fallback candidates.
     * One lock-protected commit; unchanged file/dir snapshots stay valid.
     * With RAMFS_NOTIFY, a committed rename gives a re-read/relist hint to
     * a matching watch. If publication is unavailable, the revision can
     * be refreshed by the owner; the rename status is never reversed.
     * No persistent I/O or permission changes. */
    int32_t (*rename_ramfs_noreplace)(uint64_t owner, const char *from, uint32_t from_len,
                                       const char *to, uint32_t to_len);

    /* Optional v1 tail under the same RAMFS_RENAME option. Both endpoints
     * must already be different RAMFS regular files. A source identical
     * to its destination returns INVALID, a missing endpoint NOT_FOUND,
     * a directory endpoint IS_DIR, and an active edit on either BUSY.
     * One RAMFS lock protects validation and commit: the source name is
     * removed and its bytes appear at the destination. Prior snapshots
     * are not changed. Ownership, paths, reserved namespaces and watch
     * rules are as for no-replace. No file locks, CAS or durable save. */
    int32_t (*rename_ramfs_replace)(uint64_t owner, const char *from, uint32_t from_len,
                                     const char *to, uint32_t to_len);

    /* Optional v1 tail, with RAMFS. A current regular RAMFS file identity,
     * never a slot, pointer, descriptor or claim that old snapshots came
     * from the current object. Canonical absolute RAMFS path with existing
     * parents, no reserved device/data namespaces or mount routing. Value
     * is nonzero and unique within this boot, but is not a content revision.
     * Trusted kernel context, nonzero caller label, valid output cleared
     * on every failure. This neither pins a node nor authorizes an action. */
    int32_t (*ramfs_file_identity)(uint64_t owner, const char *path, uint32_t len, uint64_t *out);

    /* Optional v1 tail for trusted callers with a VFS reference. Explicit
     * RAMFS only, same canonical path rules as ramfs_file_identity. Capture
     * the current identity, byte revision and all bytes under one lock.
     * expected=NULL captures unconditionally; a nonzero expected pair
     * must still identify the exact object at this path with those bytes,
     * or return STALE (also if it is gone or no longer a regular file).
     * Comparisons do not pin or lock a file after return. All valid output
     * storage is zero on failure; bytes after len and reserved are zero.
     * Capture and refresh report RANGE, never a truncated copy, for
     * current RAMFS_PAGES files exceeding the fixed v1 output capacity.
     * The input path, expected and out spans must be valid and disjoint.
     * Does not retroactively associate a stamp with any older snapshot. */
    int32_t (*capture_ramfs_versioned)(uint64_t owner, const char *path, uint32_t len,
                                       const struct os_ramfs_file_stamp_v1 *expected,
                                       struct os_ramfs_versioned_file_v1 *out);

    /* Optional v1 tail, requires RAMFS and a trusted kernel context.
     * Whole-file replacement at a canonical RAMFS path (no create).
     * expected is required and both fields must be nonzero. Under the
     * same RAMFS lock, a missing/non-regular or different object/version
     * returns STALE before any mutation. A matching active editor returns
     * BUSY; a changed write at the revision limit returns FULL. Route
     * and length checks are as for write_file_path; explicit reserved
     * paths are not writable here. NULL bytes allowed only with len=0.
     * Failed saves leave bytes, version and notifications unchanged.
     * Successful equal-byte saves keep the stamp and still notify the
     * existing file observer. Neither case adds a directory entry.
     * Buffers are valid and readable throughout. No disk I/O or user ABI. */
    int32_t (*replace_ramfs_if_current)(uint64_t owner, const char *path, uint32_t len,
                                        const struct os_ramfs_file_stamp_v1 *expected,
                                        const uint8_t *bytes, uint32_t bytes_len);

    /* Optional v1 tail; verify size and callback. Trusted kernel only,
     * enabled by RAMFS_DELETE_NOTIFY. Requires a nonzero expected identity
     * and revision for an existing ordinary file at a canonical, non-reserved
     * RAMFS absolute path. No directory, recursive or volume operation.
     * Missing, non-regular or mismatched object/version returns STALE.
     * A matching active editor returns BUSY. Failures do not mutate or
     * notify. Success retires the object, leaves older snapshots intact
     * and hints once to the exact-file or direct-parent watch, if present.
     * Existing Shell removal does not use this interface. Valid readable
     * inputs held throughout; no disk I/O or user ABI. */
    int32_t (*remove_ramfs_if_current)(uint64_t owner, const char *path, uint32_t len,
                                       const struct os_ramfs_file_stamp_v1 *expected);

#if (defined(OS_RAMFS_REFRESH) && OS_RAMFS_REFRESH) || (defined(OS_RAMFS_TIMES) && OS_RAMFS_TIMES) || \
    (defined(OS_VFS_EXT4_DATA) && OS_VFS_EXT4_DATA)
    /* Optional v1 tail; verify size and callback. Trusted kernel only.
     * Slot retained as NULL when a later tail alone is enabled.
     * inout is a valid aligned, initialized, exclusive private buffer,
     * disjoint from path. First pass zero; thereafter use only the buffer
     * returned by this same API, unmodified and not shared or lent.
     * Recheck the explicit RAMFS path and current regular file under the
     * existing lock. UNCHANGED means the same identity, revision and len;
     * no bytes are accessed in the payload and the buffer stays unchanged.
     * OK replaces the whole snapshot, zeroing the unused tail. A valid
     * buffer is all zero on any failure. Do not serve the old contents
     * after failure. This is conditional transfer, not a permission check,
     * live handle, pin, shared cache, or guarantee of future currency. */
    int32_t (*refresh_ramfs_versioned)(uint64_t owner, const char *path, uint32_t len,
                                       struct os_ramfs_versioned_file_v1 *inout);
#endif
#if (defined(OS_RAMFS_TIMES) && OS_RAMFS_TIMES) || (defined(OS_VFS_EXT4_DATA) && OS_VFS_EXT4_DATA)
    /* Optional v1 tail. Check abi.size and callback. Same explicit,
     * canonical regular RAMFS path and caller rules as ramfs_file_identity.
     * Capture current stamp, length and times in one lock, without reading
     * the payload or marking an access. Not stat_snapshot: later writes can
     * change this result. Only the stamp identifies a byte revision.
     * Nominal Unix ns may jump or run backwards. Check each support bit;
     * unsupported fields are zero. Missing RAMFS provider tail: UNSUPPORTED.
     * A valid, disjoint out is zero on error.
     * No authorization, new handle, persistent medium or user interface. */
    int32_t (*query_ramfs_times)(uint64_t owner, const char *path, uint32_t len,
                                 struct os_ramfs_file_times_v1 *out);
#endif
#if defined(OS_VFS_EXT4_DATA) && OS_VFS_EXT4_DATA
    /* Optional v1 tail. Check abi.size and callback. Explicit public data
     * only: a canonical GPT PARTUUID (36 bytes), expected FS UUID (16
     * canonical bytes) and absolute path under the ext4 probe limits.
     * A trusted, serialized service supplies disjoint kernel spans.
     * Every open rechecks both IDs and captures 1..8192 bytes; files with
     * any execute bit are unsupported. One such handle system-wide, from
     * the normal pool (FULL if occupied). Use read (<=1024 per transfer),
     * stat_snapshot and close. A valid out is cleared on failure.
     * No cross-open reuse, live media view, mount or authorization. */
    int32_t (*open_ext4_data)(uint64_t owner, uint32_t flags, const char *key, uint32_t key_len,
                              const uint8_t expected_uuid[16], const char *path, uint32_t path_len,
                              struct os_vfs_opened_v1 *out);
#endif
};

/* Private v1 provider hook. A successful callback returns len <= 1024.
 * The destination is temporary kernel storage and discarded on failure. */
struct os_file_snapshot_v1 { uint32_t len; uint8_t bytes[OS_VFS_BYTES_MAX_V1]; };
/* Private Rust/C extension for the trusted ext4 adapters. The legacy
 * os_file_snapshot_v1 storage and provider ABI stay unchanged. */
struct os_vfs_unix_meta_v1 { uint32_t supported, uid, gid, mode; };
/* Private bounded directory provider output, never exposed to users. */
struct os_dir_capture_v1 {
    uint32_t count;
    struct os_vfs_dir_entry_v1 entries[OS_VFS_DIR_ENTRIES_MAX_V1];
};
typedef int32_t os_dir_snapshot_read_v1(const uint8_t *, uint32_t, struct os_dir_capture_v1 *);
typedef int32_t os_file_snapshot_read_v1(const uint8_t *, uint32_t, struct os_file_snapshot_v1 *);
typedef int32_t os_file_atomic_write_v1(uint32_t mode, const uint8_t *path, uint32_t path_len,
                                        const uint8_t *bytes, uint32_t bytes_len);
/* Optional RAMFS provider tail; created is 0 on error and every update of
 * an existing file, 1 only when that same writer transaction adds a file. */
struct os_file_write_result_v1 { int32_t status; uint32_t created; };
typedef struct os_file_write_result_v1 os_file_atomic_write_result_v1(
    uint32_t mode, const uint8_t *path, uint32_t path_len, const uint8_t *bytes, uint32_t bytes_len);
typedef int32_t os_file_probe_directory_v1(const uint8_t *path, uint32_t path_len);
typedef int32_t os_file_rename_noreplace_v1(const uint8_t *from, uint32_t from_len,
                                            const uint8_t *to, uint32_t to_len);
typedef int32_t os_file_identity_v1(const uint8_t *path, uint32_t len, uint64_t *out);
typedef int32_t os_file_versioned_capture_v1(const uint8_t *, uint32_t,
                                             const struct os_ramfs_file_stamp_v1 *,
                                             struct os_ramfs_versioned_file_v1 *);
typedef int32_t os_file_conditional_replace_v1(const uint8_t *, uint32_t,
                                               const struct os_ramfs_file_stamp_v1 *,
                                               const uint8_t *, uint32_t);
typedef int32_t os_file_conditional_remove_v1(const uint8_t *, uint32_t,
                                              const struct os_ramfs_file_stamp_v1 *);
#if defined(OS_RAMFS_REFRESH) && OS_RAMFS_REFRESH
typedef int32_t os_file_refresh_v1(const uint8_t *, uint32_t, struct os_ramfs_versioned_file_v1 *);
#endif
#if defined(OS_RAMFS_TIMES) && OS_RAMFS_TIMES
typedef int32_t os_file_times_v1(const uint8_t *, uint32_t, struct os_ramfs_file_times_v1 *);
#endif

#endif
