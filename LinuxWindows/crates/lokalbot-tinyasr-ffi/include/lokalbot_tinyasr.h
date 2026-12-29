#ifndef LOKALBOT_TINYASR_H
#define LOKALBOT_TINYASR_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LbTinyAsrModel LbTinyAsrModel;
typedef struct LbTinyAsrLid LbTinyAsrLid;

int lb_tinyasr_version(void);

LbTinyAsrModel *lb_tinyasr_model_load(
    const char *tzf_path,
    const char *vad_path,
    int threads,
    char **error_out);

void lb_tinyasr_model_free(LbTinyAsrModel *model);

LbTinyAsrLid *lb_tinyasr_lid_load(
    const char *lid_path,
    const char *vad_path,
    int threads,
    char **error_out);

void lb_tinyasr_lid_free(LbTinyAsrLid *lid);

int lb_tinyasr_lid_detect(
    LbTinyAsrLid *lid,
    const float *samples,
    size_t sample_count,
    const char *candidates_csv,
    char **json_out,
    char **error_out);

int lb_tinyasr_transcribe(
    LbTinyAsrModel *model,
    const float *samples,
    size_t sample_count,
    const char *language,
    const char *context_phrases_json,
    int beam_width,
    char **json_out,
    char **error_out);

int lb_tinyasr_gunzip_file(
    const char *src_path,
    const char *dst_path,
    char **error_out);

void lb_tinyasr_string_free(char *s);

#ifdef __cplusplus
}
#endif

#endif
