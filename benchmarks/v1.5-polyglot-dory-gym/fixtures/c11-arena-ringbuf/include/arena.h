#ifndef COLONY_ARENA_H
#define COLONY_ARENA_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef enum ArenaStatus {
    ARENA_OK = 0,
    ARENA_ERR_INVALID = -1,
    ARENA_ERR_OOM = -2,
    ARENA_ERR_OVERFLOW = -3
} ArenaStatus;

typedef struct BumpArena {
    uint8_t *buf;
    size_t capacity;
    size_t offset;
} BumpArena;

ArenaStatus bump_arena_init(BumpArena *arena, uint8_t *backing, size_t capacity);
void bump_arena_reset(BumpArena *arena);

#endif
