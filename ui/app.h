#pragma once
#include <cstdint>
#include "rust/cxx.h"
namespace ds {
std::int32_t run();
#ifdef DS_UI_TESTS
void verify_ui(rust::Str output);
#endif
} // namespace ds
