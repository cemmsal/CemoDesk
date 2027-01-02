// mobil/cekirdek/src/ios.rs
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

void cemo_birak(char *p);
void cemo_yeni_anahtar(uint8_t *p32);
bool cemo_kur(const uint8_t *anahtar32, const char *takma, const char *cihaz);
bool cemo_baglan(const char *hedef, const char *sifre, uint32_t nesil);
char *cemo_durum(uint64_t surum, int32_t ms);
char *cemo_olcum(void);
int64_t cemo_kare(uint8_t *p, size_t n, int32_t ms);
bool cemo_ses(int16_t *p, int32_t kare);
bool cemo_cozuldu(uint32_t seq);
int64_t cemo_imlec(void);
void cemo_yaz(const char *s);
void cemo_metin(const char *s);
void cemo_yapistir(const char *s);
char *cemo_pano(void);
int64_t cemo_dokun(bool yuzey, int32_t tur, int32_t no, float x, float y, float sx, float sy, float en, float boy, bool yakin, int64_t t);
void cemo_emir(int32_t n, int32_t deger);
