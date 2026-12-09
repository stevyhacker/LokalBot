#ifndef LOKALBOT_INFER_H
#define LOKALBOT_INFER_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define LB_INFER_ABI_VERSION 1u

typedef enum {
    LB_ROLE_THINK = 0,
    LB_ROLE_AUTOCOMPLETE = 1,
    LB_ROLE_EMBEDDER = 2,
    LB_ROLE_MEDIA_EMBEDDER = 3,
    LB_ROLE_ASR = 4,
    LB_ROLE_VISION = 5,
} lb_infer_role_t;

typedef enum {
    LB_PRIO_AUTOCOMPLETE = 0,
    LB_PRIO_INTERACTIVE  = 1,
    LB_PRIO_PROCESSING   = 2,
    LB_PRIO_BACKGROUND   = 3,
} lb_infer_priority_t;

typedef enum {
    LB_GRAMMAR_NONE = 0,
    LB_GRAMMAR_JSON_SCHEMA = 1,
    LB_GRAMMAR_TOKEN_HEAL_PREFIX = 2,
    LB_GRAMMAR_LARK = 3,
} lb_infer_grammar_kind_t;

typedef struct {
    uint32_t abi_version;
    lb_infer_role_t role;
    lb_infer_priority_t priority;
    const char *model_path;
    const char *projector_path;
    const char *prompt_utf8;
    size_t prompt_len;
    const char *shared_prefix_key;
    uint32_t shared_prefix_bytes;
    lb_infer_grammar_kind_t grammar_kind;
    const char *grammar_payload;
    int32_t max_answer_tokens;
    int32_t max_thinking_tokens;
    float temperature;
    float top_p;
    int32_t top_k;
    float min_p;
    uint32_t flags;
} lb_infer_request_t;

typedef struct {
    uint8_t event_kind;
    const char *text_utf8;
    size_t text_len;
    float first_word_confidence;
    uint32_t prompt_tokens;
    uint32_t cached_tokens;
    uint32_t generated_tokens;
    uint32_t draft_accepted;
    uint32_t draft_proposed;
    double ttft_ms;
    double decode_tps;
} lb_infer_event_t;

typedef struct lb_infer_client lb_infer_client_t;

typedef int (*lb_infer_event_cb)(const lb_infer_event_t *event, void *user_data);

lb_infer_client_t *lb_infer_client_connect(const char *socket_path, const char *bearer_token);
void               lb_infer_client_free(lb_infer_client_t *client);
uint64_t           lb_infer_submit(lb_infer_client_t *client, const lb_infer_request_t *req,
                                   lb_infer_event_cb cb, void *user_data);
void               lb_infer_abort(lb_infer_client_t *client, uint64_t request_id);
int                lb_infer_residency_snapshot(lb_infer_client_t *client, char **json_out);
void               lb_infer_string_free(char *s);

#ifdef __cplusplus
}
#endif

#endif
