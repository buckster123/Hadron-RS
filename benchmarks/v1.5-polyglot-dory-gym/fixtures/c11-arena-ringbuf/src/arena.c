#include "arena.h"

ArenaStatus bump_arena_init(BumpArena *arena, uint8_t *backing, size_t capacity) {
    if (arena == NULL || (backing == NULL && capacity > 0U)) {
        return ARENA_ERR_INVALID;
    }
    arena->buf = backing;
    arena->capacity = capacity;
    arena->offset = 0U;
    return ARENA_OK;
}

void bump_arena_reset(BumpArena *arena) {
    if (arena != NULL) {
        arena->offset = 0U;
    }
}
