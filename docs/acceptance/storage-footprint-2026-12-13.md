# Ellis REL and PHY storage footprint — 2026-12-13

Parent index: [Acceptance evidence](./INDEX.md)

## Purpose

Measure the persistent space needed to keep the same Reliquary history queryable in SQLite and PostgreSQL. Show the additional cost of approximate vector search separately. Estimate two other memory layouts using the same conversations.

## Overview

The RHELM David R. Ellis pair occupied **20.73 MiB**. Both SQL databases reconstructed the REL and PHY byte for byte from relational rows. With exact vector search, the pair used **24.6% less space than SQLite** and **53.0% less than PostgreSQL**. Adding hierarchical navigable small world (HNSW) indexes increased the SQL totals to **39.09 MiB** and **66.51 MiB**.

The [first run](storage-footprint-2026-12-13.json) and [repeat run](storage-footprint-2026-12-13-repeat.json) agree on every field except start and finish times. Both record the source file hashes, software versions, benchmark code hashes, table counts, storage breakdowns, reconstruction hashes and query results.

## Full history

| Layout | Before HNSW (MiB) | Extra HNSW space (MiB) | Measured total (MiB) | Total bytes | Total / native |
|---|---:|---:|---:|---:|---:|
| REL 2.1 + PHY 2.1 | 20.73 | — | **20.73** | 21,737,110 | 1.00× |
| SQLite 3.53.1 + Vectorlite 0.2.0 | 27.50 | 11.59 | **39.09** | 40,987,060 | 1.89× |
| PostgreSQL 18.7 + pgvector 0.8.7 | 44.11 | 22.40 | **66.51** | 69,738,496 | 3.21× |

One MiB is 1,048,576 bytes. Before HNSW, both SQL layouts already support exact cosine search and have text, graph, provenance and history indexes. This puts SQLite at **1.33×** and PostgreSQL at **2.13×** the size of the pair. The native files contain packed vectors and no persisted HNSW graph. The last column compares the complete configurations measured here. It makes no assumption about matching query latency.

The fixture was `rhelm-david-r-ellis-pre-relationship` from `reliquary-fixtures` at `ff667d1fd96dbb3c807a83beb699226266b80252`. The reader used Reliquary `c6f26205020c839c3e3740231efce67ccba64573`. The 18,036,258-byte REL and 3,700,852-byte PHY contain 75 sessions, 2,972 messages, 2,428 Memory revisions and 2,862 embeddings. The 1,024-dimensional float32 vectors alone occupy 11.18 MiB.

### What counted

- **SQLite** used 28,835,840 bytes after bulk load and vacuum. Adding the virtual tables grew the database by 4,096 bytes. The five [Vectorlite](https://github.com/1yefuwang1/vectorlite) index files added another 12,147,124 bytes. The database retains the original vector values. Text search uses external-content FTS5.
- **PostgreSQL** used 29.91 MiB for tables, TOAST and auxiliary storage after bulk load and vacuum, 14.20 MiB for B-tree and GIN indexes, and 22.40 MiB for [pgvector HNSW](https://github.com/pgvector/pgvector#hnsw). The measurement sums `pg_total_relation_size` across application tables. Text search uses GIN over normalized words.
- **Exclusions** cover server binaries, system catalogs, journals, WAL, caches, temporary files, backups and benchmark output. The native measurement sums the two original file lengths. This comparison covers one frozen pair and fresh SQL loads.

### Preservation and retrieval checks

The loader decomposed 54,435 frames into 180,645 rows across 45 tables. It retained one 113,404-byte legacy Freshness attestation as original evidence alongside its decoded settlement. Each database returned every column for comparison against the source records. The encoder rebuilt both owners from those returned values, without reading the original files or using a table of raw frames. Both reconstructed SHA-256 hashes matched the fixture manifest in each run.

| Check | Result in both engines |
|---|---|
| History | All 16,946 version timestamps and 2,428 revision source chains checked. Memory and graph snapshots matched at 24 points, including points inside grouped writes. |
| Current state | 1,236 latest Memory revisions (78 archived), 127 Entities, 16,899 active edges, 725 Freshness scores and 1,686 current vectors. |
| Relationships and processing | Two-hop traversal matched 270 destinations. Joins covered 511 cross-owner creations, 4,146 Entity decisions, 13,931 evaluated pairs and 30,539 score effects. |
| Text and hybrid search | Eight queries matched 920 native Archive fragment hits with the same term and frequency counts. Memory text search matched 284 hits. Both SQL engines produced the same ordered top ten for one equal-weight text and cosine query. |
| Vector search | Exact cosine matched an exhaustive reference. Each HNSW implementation recovered 250 of 250 expected top-ten neighbors across 25 probes. |

Five indexes separate compatible embedding profiles and search domains. They include the 1,686 current vectors and 1,176 historical vectors. Each used cosine distance, `M=16`, `ef_construction=64` and search `ef=100`. SQLite reopened the database and its index files before verification. PostgreSQL used `enable_sort=off` only during approximate search checks to discourage a sorted scan. The harness confirmed index use with `EXPLAIN`. These checks cover the listed reads and observed recall. They do not establish parity for every ranking, write or recovery operation.

## Honcho and Hindsight estimates

The following PostgreSQL layouts reuse the Ellis conversations and 1,236 latest Memory records. They omit the full Reliquary revision history. The figures measure populated tables and indexes modeled on upstream schemas. Neither product’s ingestion pipeline ran.

| Modeled layout | Dimensions | Vector rows | Before HNSW (MiB) | HNSW (MiB) | Total (MiB) |
|---|---:|---:|---:|---:|---:|
| Hindsight, pinned default | 384 | 1,236 | 12.80 | 2.45 | **15.25** |
| Hindsight, matched width | 1,024 | 1,236 | 17.27 | 9.69 | **26.96** |
| Honcho, matched width | 1,024 | 4,208 | 35.91 | 32.88 | **68.79** |
| Honcho, pinned default | 1,536 | 4,208 | 46.89 | 32.88 | **79.77** |

The [Hindsight model](https://github.com/vectorize-io/hindsight/blob/46cdfe528a594c9635403a9346e24b2a05d8496a/hindsight-api-slim/hindsight_api/models.py) embeds facts and keeps 75 source documents, 1,435 chunks, 110 merged entities and 15,582 memory links. The [Honcho model](https://github.com/plastic-labs/honcho/blob/23a54b7255f336d06decb47ab63ab627d53c240e/src/models.py) embeds each of the 2,972 messages in addition to 1,236 conclusions. Matching dimensions leaves that difference in vector counts intact.

At 1,024 dimensions each projection reused 1,189 fact embeddings. All remaining vectors were deterministic dense float32 stand-ins, including every vector at the pinned [Hindsight](https://github.com/vectorize-io/hindsight/blob/46cdfe528a594c9635403a9346e24b2a05d8496a/hindsight-api-slim/hindsight_api/config.py#L1470-L1531) and [Honcho](https://github.com/plastic-labs/honcho/blob/23a54b7255f336d06decb47ab63ab627d53c240e/src/config.py#L896-L912) defaults. Actual extraction, chunking, consolidation, summaries and indexing can change those sizes.

## Previously measured search performance

The [November 20 Lodestone comparison](https://github.com/Lokee86/lodestone/blob/ba67b28a463b63c65e9dbe1120bd8205f1784cdd/docs/development/packed-segment-benchmark.md#L76-L95) used a separate 28-day Archive. Its 2,862 searchable vectors came from a single 1,024-dimensional profile. The test ranked by inner product using 20 held-out queries and five timed rounds after warm-up. PostgreSQL timings included the localhost client call.

| Search mode | Top-10 p95 | Observed recall@10 |
|---|---:|---:|
| Lodestone packed exact | 0.839 ms | 100% |
| pgvector exact | 10.998 ms | 100% |
| pgvector HNSW | 0.774 ms | 100% |

On that workload, pgvector came close to packed exact latency with HNSW. Its reported setting used `M=16`, `ef_construction=100` and search `ef=32`. The Ellis runs measured storage and checked results. They supplied no latency measurements for SQLite or PostgreSQL. The [December 2 Reliquary test](local-performance-2026-12-02.md#archive-and-ordinary-recall) separately records first-query and steady-state timings for exact and hybrid Archive search.

## Related docs

- [Storage and durable state](../architecture/storage.md)
- [Ellis owner migration](owner-history-migration-other-pairs-2026-11-19.md)
- [Benchmark overview](../../README.md#storage-footprint)

## Notes

The record is dated December 13 in Vancouver. Both JSON reports use UTC timestamps on December 14. They contain measurements and hashes. The fixture files, generated databases and local benchmark harness remain outside this repository.
