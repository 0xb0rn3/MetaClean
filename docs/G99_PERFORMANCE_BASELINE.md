# On-device performance and precision baseline

## Required floor

The minimum supported Android performance class is the **MediaTek Helio G99** class (Galaxy A16 4G). Newer 2023+ phones should scale up without changing the conservative matching and deletion rules.

No physical Galaxy A16 benchmark has been completed for this branch yet.

## Inference pipeline

- Rust owns hashing, image decoding, MobileNet embedding inference and match decisions.
- Android is a narrow MediaStore descriptor/consent bridge; it does not run a second AI runtime.
- Exact SHA-256 matches are the only automatic duplicate class eligible for bulk Trash approval.
- dHash/pHash screen images cheaply. The MobileNet embedding model is only run for borderline candidate pairs, then a strict cosine threshold refines review groups.
- Visual similarity is always a review suggestion. It cannot authorize deletion or replacement.
- A clean replacement is written into a dedicated MetaClean/CLEANED folder, read back and SHA-256 verified before Android is asked to delete the original.
- If Android does not confirm deletion, the original remains and the UI says so.

## Helio G99 release acceptance measurements

Record a 500-photo mixed-format scan and a 100-video metadata scan on the physical A16 4G. Repeat on at least one 2023+ higher tier device.

| Measure | G99 acceptance target | Status |
|---|---:|---|
| Incremental hash pass | Bounded memory and no full-size duplicate pixel copies | Code path designed; device profiling pending |
| MobileNet visual inference | Only runs on hash-prefiltered borderline pairs | Implemented; device benchmark pending |
| Gallery scan | Chunked / cancellable, UI remains responsive | Requires physical-device validation |
| Replacement safety | SHA-256 read-back before Android Delete request | Implemented; device validation pending |
| Visual-only deletion | Never permitted | Explicitly prohibited in code path |

Targets above define acceptance work; they are not performance claims. Record P50/P95 timings, peak memory and thermal behaviour before marking the Helio G99 baseline verified.

## Precision rules

An AI match means “inspect these items,” not “delete these items.” If confidence is not high enough, leave the media ungrouped or mark it for review. Never use an embedding similarity threshold as proof that two files are interchangeable. The app retains the user’s original until Android's system Delete confirmation has actually been observed.
