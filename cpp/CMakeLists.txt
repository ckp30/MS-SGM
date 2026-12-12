cmake_minimum_required(VERSION 3.20)
project(ms_sgm_bridge LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

option(MS_SGM_USE_EMP "Build against EMP (emp-ag2pc/emp-ot/emp-tool)" OFF)
option(MS_SGM_ENABLE_VAES512 "Enable VAES/AVX-512 flags (x86_64 only)" OFF)

# Allow callers to point at a custom EMP install (common on target machines).
set(EMP_PREFIX "" CACHE PATH "Prefix where emp-tool/emp-ot/emp-ag2pc are installed")
set(EMP_INCLUDE_DIR "" CACHE PATH "Override EMP include dir")
set(EMP_LIB_DIR "" CACHE PATH "Override EMP lib dir")

add_library(ms_sgm_bridge STATIC
    src/ms_sgm_bridge.cpp
)

target_include_directories(ms_sgm_bridge
    PUBLIC
        ${CMAKE_CURRENT_SOURCE_DIR}/include
)

if(MS_SGM_USE_EMP)
    target_compile_definitions(ms_sgm_bridge PRIVATE MS_SGM_USE_EMP=1)
    find_package(OpenSSL REQUIRED)

    # Search hints: explicit vars, then EMP_PREFIX, then common system prefixes.
    set(_emp_prefix_hints)
    if(EMP_PREFIX)
        list(APPEND _emp_prefix_hints "${EMP_PREFIX}")
    endif()
    list(APPEND _emp_prefix_hints /usr/local /usr /opt/emp /opt/emp-toolkit $ENV{HOME}/emp $ENV{HOME}/opt)

    find_path(EMP_TOOL_INCLUDE_DIR
        NAMES emp-tool/emp-tool.h
        HINTS ${EMP_INCLUDE_DIR} ${_emp_prefix_hints}
        PATH_SUFFIXES include
    )
    find_library(EMP_TOOL_LIB
        NAMES emp-tool
        HINTS ${EMP_LIB_DIR} ${_emp_prefix_hints}
        PATH_SUFFIXES lib lib64
    )
    find_library(EMP_AG2PC_LIB
        NAMES emp-ag2pc
        HINTS ${EMP_LIB_DIR} ${_emp_prefix_hints}
        PATH_SUFFIXES lib lib64
    )
    # emp-ot may be header-only in some installs but link if present.
    find_library(EMP_OT_LIB
        NAMES emp-ot
        HINTS ${EMP_LIB_DIR} ${_emp_prefix_hints}
        PATH_SUFFIXES lib lib64
    )

    if(NOT EMP_TOOL_INCLUDE_DIR)
        message(FATAL_ERROR "emp-tool headers not found (emp-tool/emp-tool.h). Set EMP_PREFIX or EMP_INCLUDE_DIR.")
    endif()
    if(NOT EMP_TOOL_LIB)
        message(FATAL_ERROR "libemp-tool not found. Set EMP_PREFIX or EMP_LIB_DIR.")
    endif()
    # emp-ag2pc is header-only in common layouts; linking is optional.
    if(NOT EMP_AG2PC_LIB)
        message(STATUS "libemp-ag2pc not found (header-only layout is OK); continuing without it.")
    endif()

    # Treat EMP headers as system headers to suppress third-party warnings.
    target_include_directories(ms_sgm_bridge SYSTEM PUBLIC ${EMP_TOOL_INCLUDE_DIR})
    set(_emp_libs)
    if(EMP_AG2PC_LIB)
        list(APPEND _emp_libs ${EMP_AG2PC_LIB})
    endif()
    list(APPEND _emp_libs ${EMP_TOOL_LIB})
    if(EMP_OT_LIB)
        list(APPEND _emp_libs ${EMP_OT_LIB})
    endif()
    # Optional deps commonly required by EMP builds.
    find_library(GMP_LIB NAMES gmp)
    find_library(RELIC_LIB NAMES relic)
    if(RELIC_LIB)
        list(APPEND _emp_libs ${RELIC_LIB})
    endif()
    if(GMP_LIB)
        list(APPEND _emp_libs ${GMP_LIB})
    endif()
    list(APPEND _emp_libs OpenSSL::Crypto OpenSSL::SSL pthread)
    target_link_libraries(ms_sgm_bridge PUBLIC ${_emp_libs})

    message(STATUS "MS-SGM EMP include: ${EMP_TOOL_INCLUDE_DIR}")
    message(STATUS "MS-SGM EMP libs: ${_emp_libs}")
endif()

# Hardware-specific flags (HAL dispatch). Keep portable defaults; opt-in for VAES-512.
if(CMAKE_SYSTEM_PROCESSOR MATCHES "x86_64|AMD64")
    target_compile_options(ms_sgm_bridge PRIVATE -maes -mpclmul -msse4.2 -Wall -Wextra -O2)
    if(MS_SGM_ENABLE_VAES512)
        target_compile_options(ms_sgm_bridge PRIVATE -mvaes -mavx512f)
    endif()
elseif(CMAKE_SYSTEM_PROCESSOR MATCHES "aarch64|arm64|ARM64")
    target_compile_options(ms_sgm_bridge PRIVATE -march=armv8-a+crypto -Wall -Wextra -O2)
endif()

# Export compile commands for tooling/clangd.
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
