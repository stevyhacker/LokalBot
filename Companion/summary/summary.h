#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct lb_draft lb_draft;
typedef int32_t (*lb_cancelled)(void);

const char * lb_summary_url(void);
const char * lb_summary_digest(void);
int64_t lb_summary_size(void);
lb_draft * lb_summary_run(const char * path, const char * transcript, lb_cancelled cancelled);
lb_draft * lb_cleanup_run(const char * path, const char * transcript, lb_cancelled cancelled);
int32_t lb_draft_count(const lb_draft * draft);
const char * lb_draft_source(const lb_draft * draft, int32_t index);
const char * lb_draft_text(const lb_draft * draft, int32_t index);
void lb_draft_free(lb_draft * draft);

#ifdef __cplusplus
}
#endif
