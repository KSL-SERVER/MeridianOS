#ifndef OS_ACCOUNTS_H
#define OS_ACCOUNTS_H

#include <os/module.h>
enum { OS_ACCOUNTS_SCHEMA_V1=1, OS_ACCOUNTS_MAX=8, OS_GROUPS_MAX=8, OS_ACCOUNT_NAME_BYTES=24 };
enum { OS_ACCOUNT_ENTRY=1, OS_GROUP_ENTRY=2 };
enum {
    OS_ACCOUNTS_OK, OS_ACCOUNTS_UNAVAILABLE, OS_ACCOUNTS_VERSION, OS_ACCOUNTS_INVALID,
    OS_ACCOUNTS_STALE, OS_ACCOUNTS_DUPLICATE, OS_ACCOUNTS_NO_GROUP,
    OS_ACCOUNTS_NOT_FOUND, OS_ACCOUNTS_LIMIT
};
struct os_account_name_v1 { uint8_t bytes[OS_ACCOUNT_NAME_BYTES]; };
struct os_account_row_v1 { struct os_account_name_v1 name; uint32_t uid, primary_gid; };
struct os_group_row_v1 { struct os_account_name_v1 name; uint32_t gid, reserved; };
struct os_accounts_rows_v1 {
    uint32_t accounts, groups;
    struct os_account_row_v1 users[OS_ACCOUNTS_MAX];
    struct os_group_row_v1 group[OS_GROUPS_MAX];
};
struct os_accounts_proposal_v1 {
    uint32_t version, size;
    uint64_t expected_generation;
    struct os_accounts_rows_v1 rows;
};
struct os_accounts_head_v1 { uint64_t generation; uint32_t status, accounts, groups, reserved; };
struct os_accounts_query_v1 {
    uint64_t generation;
    uint32_t kind, id;
    struct os_account_name_v1 name;
};
struct os_accounts_entry_v1 {
    uint64_t generation;
    uint32_t status, kind, id, primary_gid;
    struct os_account_name_v1 name;
};

/* Volatile, kernel-internal metadata only. Acquire a module reference and
 * hold it through all calls, made on the serialized BSP service thread.
 * Nothing here establishes an identity, membership claim or permission.
 *
 * Replacements use schema v1, exact size/expected live generation and
 * zero storage beyond declared counts. Names are case-sensitive ASCII
 * 1..23, initial a–z, then a–z/0–9/_/-, with NUL and all-zero tail.
 * IDs are 1..UINT32_MAX-1; zero and UINT32_MAX are not directory IDs.
 * Names and IDs are unique within each namespace; a user may share a
 * name/number with a group. Every user refers to a listed primary GID.
 *
 * Queries carry the exact current generation and either an ID plus name
 * all-zero, or ID=0 plus a valid name; group results have primary_gid=0.
 * All returned metadata is by value and zero on errors except status.
 * Failed replacement leaves previous data and generation unchanged.
 * Activate with an empty catalogue; stop clears it and revisions never
 * repeat on restart. Not a persistent format, credential or user ABI. */
struct os_accounts_module_v1 {
    struct os_module_iface_v1 abi;
    struct os_accounts_head_v1 (*head)(void);
    uint32_t (*replace)(struct os_accounts_proposal_v1);
    struct os_accounts_entry_v1 (*lookup)(struct os_accounts_query_v1);
};

#endif
