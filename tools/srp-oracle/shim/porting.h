#pragma once
#include <cstddef>
namespace porting { inline bool secure_rand_fill_buf(void*, size_t) { return false; } }
