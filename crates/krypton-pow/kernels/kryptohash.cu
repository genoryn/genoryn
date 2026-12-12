// KryptoHash v1 CUDA kernels. Compiled to PTX (CUDA 11.8) with:
//   nvcc -ptx -arch=compute_75 -O3 --use_fast_math -o kernels/kryptohash.ptx kernels/kryptohash.cu
//   nvcc -ptx -arch=compute_60 -O3 --use_fast_math -o kernels/kryptohash_sm60.ptx kernels/kryptohash.cu
// The PTX is JIT-compiled by the driver for the installed GPU (GTX 10 series and newer):
// src/cuda.rs loads the compute_60 build on compute capability 6.0 to 7.4, the other from 7.5.
// Search kernels: kh_search (one thread per hash, the fallback) and the lane kernels
// kh_search_l8 (the default) and kh_search_l4, where 8 or 4 threads load each dataset pair
// together; src/cuda.rs checks the lane kernel against the CPU before it mines with it.

typedef unsigned int uint;
typedef unsigned long long ulong;
#define KH_FN __device__ __forceinline__
#define KH_G
#define KH_UNROLL _Pragma("unroll 2")
// One 128-byte dataset pair as eight read-only 16-byte loads.
#define KH_LOAD_PAIR(ds, p, d)                                              \
    {                                                                      \
        const uint4* q = (const uint4*)(ds + (ulong)(p) * 32);             \
        _Pragma("unroll") for (int v = 0; v < 8; v++) {                    \
            uint4 x = __ldg(q + v);                                        \
            d[4 * v] = x.x; d[4 * v + 1] = x.y; d[4 * v + 2] = x.z; d[4 * v + 3] = x.w; \
        }                                                                  \
    }
#include "kh_core.h"

extern "C" __global__ void kh_dataset(const uint* __restrict__ cache, uint n, uint* __restrict__ dataset,
                                      uint start, uint count) {
    uint gid = blockIdx.x * blockDim.x + threadIdx.x;
    if (gid >= count) return;
    uint i = start + gid;
    uint out[16];
    kh_item(cache, n, i, out);
    uint4* dst = (uint4*)(dataset + (ulong)i * 16);
    dst[0] = make_uint4(out[0], out[1], out[2], out[3]);
    dst[1] = make_uint4(out[4], out[5], out[6], out[7]);
    dst[2] = make_uint4(out[8], out[9], out[10], out[11]);
    dst[3] = make_uint4(out[12], out[13], out[14], out[15]);
}

// header: 8 words, target: 8 words (LE 256-bit), results[0] = count, then (lo, hi) nonce pairs.
extern "C" __global__ void kh_search(const uint* __restrict__ dataset, uint pairs, const uint* __restrict__ header,
                                     const uint* __restrict__ target, ulong start_nonce, uint count,
                                     uint* results, uint max_results) {
    ulong gid = (ulong)blockIdx.x * blockDim.x + threadIdx.x;
    if (gid >= count) return;
    ulong nonce = start_nonce + gid;
    uint hdr[8], tgt[8], h[8];
    for (int w = 0; w < 8; w++) { hdr[w] = header[w]; tgt[w] = target[w]; }
    kh_hash(dataset, pairs, hdr, nonce, h);
    if (kh_le_target(h, tgt)) {
        uint slot = atomicAdd(&results[0], 1u);
        if (slot < max_results) {
            results[1 + 2 * slot] = (uint)nonce;
            results[2 + 2 * slot] = (uint)(nonce >> 32);
        }
    }
}

// Test helper: full hash of `count` consecutive nonces.
extern "C" __global__ void kh_hash_batch(const uint* __restrict__ dataset, uint pairs, const uint* __restrict__ header,
                                         ulong start_nonce, uint count, uint* out) {
    ulong gid = (ulong)blockIdx.x * blockDim.x + threadIdx.x;
    if (gid >= count) return;
    uint hdr[8], h[8];
    for (int w = 0; w < 8; w++) hdr[w] = header[w];
    kh_hash(dataset, pairs, hdr, start_nonce + gid, h);
    for (int w = 0; w < 8; w++) out[gid * 8 + w] = h[w];
}

// ---- Lane kernels ----
// L lanes (consecutive threads of a warp) work on one hash at a time. The 128-byte mix and
// every 128-byte dataset pair are eight 16-byte pieces; lane l owns the pieces l, l + L, ...,
// so the lanes load a pair as one coalesced access. Every lane of the warp must reach every
// __shfl_sync: out-of-range nonces are hashed and dropped, never returned from early.

#define KH_ALL 0xffffffffu

KH_FN void kh_seed(const uint* hdr, ulong nonce, uint* s) {
    uint blk[16];
    for (int w = 0; w < 8; w++) blk[w] = hdr[w];
    blk[8] = (uint)nonce;
    blk[9] = (uint)(nonce >> 32);
    for (int w = 10; w < 16; w++) blk[w] = 0;
    kh_b64(blk, 40u, s);
}

// The end of kh_hash: BLAKE3 of s (64 bytes) then c (32 bytes).
KH_FN void kh_finish(const uint* s, const uint* c8, uint* out) {
    uint m[16], c[16], cv[8], o[16];
    for (int w = 0; w < 16; w++) m[w] = s[w];
    for (int k = 0; k < 8; k++) c[k] = c8[k];
    for (int k = 8; k < 16; k++) c[k] = 0;
    kh_iv(cv);
    kh_compress(cv, m, 64u, 1u, o);
    for (int w = 0; w < 8; w++) cv[w] = o[w];
    kh_compress(cv, c, 32u, 10u, o);
    for (int w = 0; w < 8; w++) out[w] = o[w];
}

KH_FN uint kh_word(uint4 x, uint c) { return c == 0 ? x.x : c == 1 ? x.y : c == 2 ? x.z : x.w; }

// Mix piece v (0..7) at the start: mix[w] = s[w & 15], ^ KH_TWEAK from word 16.
KH_FN uint4 kh_piece0(const uint* s, uint v) {
    uint q = v & 3, t = v >= 4 ? KH_TWEAK : 0u;
    uint4 x;
    x.x = (q == 0 ? s[0] : q == 1 ? s[4] : q == 2 ? s[8] : s[12]) ^ t;
    x.y = (q == 0 ? s[1] : q == 1 ? s[5] : q == 2 ? s[9] : s[13]) ^ t;
    x.z = (q == 0 ? s[2] : q == 1 ? s[6] : q == 2 ? s[10] : s[14]) ^ t;
    x.w = (q == 0 ? s[3] : q == 1 ? s[7] : q == 2 ? s[11] : s[15]) ^ t;
    return x;
}

// The 64 accesses of the hash with seed s, from this lane's mix pieces to their c words
// (c[j] is c[lane + L * j] of kh_hash). The address of an access comes from the lane that
// owns mix[a & 31].
template <int L>
KH_FN void kh_mix_lanes(const uint4* __restrict__ ds, uint pairs, const uint* s, uint lane, uint* c) {
    uint4 mix[8 / L];
#pragma unroll
    for (int j = 0; j < 8 / L; j++) mix[j] = kh_piece0(s, lane + L * j);
#pragma unroll
    for (uint a = 0; a < KH_ACCESSES; a++) {
        const uint w = a & 31, v = w >> 2;
        uint p = kh_fnv(a ^ s[0], kh_word(mix[v / L], w & 3)) % pairs;
        p = __shfl_sync(KH_ALL, p, v % L, L);
        const uint rot = (a & 15) + 1;
        const uint4* q = ds + (ulong)p * 8 + lane;
#pragma unroll
        for (int j = 0; j < 8 / L; j++) {
            uint4 d = __ldg(q + L * j);
            mix[j].x = kh_rotl(kh_fnv(mix[j].x, d.x), rot);
            mix[j].y = kh_rotl(kh_fnv(mix[j].y, d.y), rot);
            mix[j].z = kh_rotl(kh_fnv(mix[j].z, d.z), rot);
            mix[j].w = kh_rotl(kh_fnv(mix[j].w, d.w), rot);
        }
    }
#pragma unroll
    for (int j = 0; j < 8 / L; j++)
        c[j] = kh_fnv(kh_fnv(kh_fnv(mix[j].x, mix[j].y), mix[j].z), mix[j].w);
}

// One nonce per lane (as ethminer): each lane computes the BLAKE3 parts of its own hash,
// and the group runs the accesses of its L hashes one after another.
// *idx: this lane's nonce - start; its hash in h.
template <int L>
KH_FN void kh_hash_lanes(const uint4* __restrict__ ds, uint pairs, const uint* __restrict__ header,
                         ulong start, ulong* idx, uint* h) {
    const uint lane = threadIdx.x % L;
    *idx = (ulong)blockIdx.x * blockDim.x + threadIdx.x;
    uint hdr[8], s[16], cf[8];
    for (int w = 0; w < 8; w++) hdr[w] = header[w];
    kh_seed(hdr, start + *idx, s);
#pragma unroll 1
    for (uint i = 0; i < L; i++) {
        uint si[16], c[8 / L];
#pragma unroll
        for (int w = 0; w < 16; w++) si[w] = __shfl_sync(KH_ALL, s[w], i, L);
        kh_mix_lanes<L>(ds, pairs, si, lane, c);
#pragma unroll
        for (int k = 0; k < 8; k++) {
            uint x = __shfl_sync(KH_ALL, c[k / L], k % L, L);
            if (lane == i) cf[k] = x;
        }
    }
    kh_finish(s, cf, h);
}

// One nonce per group of L lanes, each lane computing all of its BLAKE3 parts.
// *idx: the group's nonce - start; its hash in h of every lane.
template <int L>
KH_FN void kh_hash_group(const uint4* __restrict__ ds, uint pairs, const uint* __restrict__ header,
                         ulong start, ulong* idx, uint* h) {
    const uint lane = threadIdx.x % L;
    *idx = (ulong)blockIdx.x * (blockDim.x / L) + threadIdx.x / L;
    uint hdr[8], s[16], c[8 / L], cf[8];
    for (int w = 0; w < 8; w++) hdr[w] = header[w];
    kh_seed(hdr, start + *idx, s);
    kh_mix_lanes<L>(ds, pairs, s, lane, c);
#pragma unroll
    for (int k = 0; k < 8; k++) cf[k] = __shfl_sync(KH_ALL, c[k / L], k % L, L);
    kh_finish(s, cf, h);
}

// kh_search and kh_hash_batch with HASH<L>; WRITES: whether this thread reports its h.
#define KH_LANE_KERNELS(NAME, HASH, L, WRITES)                                                             \
    extern "C" __global__ void kh_search_##NAME(const uint* __restrict__ dataset, uint pairs,              \
                                                const uint* __restrict__ header,                           \
                                                const uint* __restrict__ target, ulong start_nonce,        \
                                                uint count, uint* results, uint max_results) {             \
        ulong idx;                                                                                         \
        uint h[8], tgt[8];                                                                                 \
        HASH<L>((const uint4*)dataset, pairs, header, start_nonce, &idx, h);                              \
        if (idx >= count || !(WRITES)) return;                                                             \
        for (int w = 0; w < 8; w++) tgt[w] = target[w];                                                    \
        if (kh_le_target(h, tgt)) {                                                                        \
            ulong nonce = start_nonce + idx;                                                               \
            uint slot = atomicAdd(&results[0], 1u);                                                        \
            if (slot < max_results) {                                                                      \
                results[1 + 2 * slot] = (uint)nonce;                                                       \
                results[2 + 2 * slot] = (uint)(nonce >> 32);                                               \
            }                                                                                              \
        }                                                                                                  \
    }                                                                                                      \
    extern "C" __global__ void kh_hash_batch_##NAME(const uint* __restrict__ dataset, uint pairs,          \
                                                    const uint* __restrict__ header, ulong start_nonce,    \
                                                    uint count, uint* out) {                               \
        ulong idx;                                                                                         \
        uint h[8];                                                                                         \
        HASH<L>((const uint4*)dataset, pairs, header, start_nonce, &idx, h);                              \
        if (idx >= count || !(WRITES)) return;                                                             \
        for (int w = 0; w < 8; w++) out[idx * 8 + w] = h[w];                                               \
    }

// 8 lanes: one nonce per thread. 4 lanes: one nonce per 4 threads (faster than a nonce per
// thread with 4 lanes on an RTX 5090).
KH_LANE_KERNELS(l8, kh_hash_lanes, 8, true)
KH_LANE_KERNELS(l4, kh_hash_group, 4, threadIdx.x % 4 == 0)
