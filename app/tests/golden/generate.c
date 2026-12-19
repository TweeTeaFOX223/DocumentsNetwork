/*
 * 旧C版から正解データを作るためのプログラム。
 *
 * C版のソースは削除済みのため、次のコマンドで履歴から取り出して使う。
 *   git worktree add ../c-version 58b7460
 *
 * C版は時刻を乱数の種にし、未初期化のメモリを読む箇所もあるため、そのままでは
 * 結果を比較できない。リンカの --wrap で srand を種1に固定し、malloc をゼロ初期化する。
 * また、CE は exp の最終桁が違うだけで別の配置に収束する。Rust(MSVC)版と比較できるように、
 * exp と log は Windows の ucrtbase.dll のものを使う。
 *
 * 使い方(0_data の3ファイルを ./data に置き、./result を作ったディレクトリで実行):
 *   C=<c-versionの場所>/server-cgi-bin/c_file
 *   gcc -O2 -w generate.c $(ls $C/X.c | grep -v main.c) -I$C
 *     -Wl,--wrap=srand,--wrap=malloc,--wrap=exp,--wrap=log -lm -o generate
 *   ./generate <ケースのディレクトリ> <検索文書数>
 * ケースのディレクトリには、分かち書き済みのクエリを query.txt として置いておく。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

#include "copyFile.h"
#include "generateGraph.h"
#include "generateNetwork.h"
#include "preprocess.h"

void __real_srand(unsigned int seed);
void __wrap_srand(unsigned int seed) { __real_srand(1); }
void *__wrap_malloc(size_t size) { return calloc(1, size ? size : 1); }

typedef double (*mathFunction)(double);
static mathFunction ucrtExp, ucrtLog;
double __wrap_exp(double x) { return ucrtExp(x); }
double __wrap_log(double x) { return ucrtLog(x); }

static void copyText(const char *from, const char *to) {
  FILE *in = fopen(from, "r"), *out = fopen(to, "wb");
  int c;
  while ((c = getc(in)) != EOF) putc(c, out);
  fclose(in);
  fclose(out);
}

int main(int argc, char **argv) {
  static char query[1 << 20];
  char path[1024], graphPath[64];
  const char *graphs[] = {"KNN", "MST", "HML"};
  const char *files[] = {"knn", "mst", "hml"};
  const char *layouts[] = {"MDS", "CE", "KK"};

  HMODULE ucrt = LoadLibraryA("ucrtbase.dll");
  ucrtExp = (mathFunction)GetProcAddress(ucrt, "exp");
  ucrtLog = (mathFunction)GetProcAddress(ucrt, "log");

  snprintf(path, sizeof(path), "%s/query.txt", argv[1]);
  FILE *fp = fopen(path, "r");
  fgets(query, sizeof(query), fp);
  fclose(fp);
  query[strcspn(query, "\r\n")] = '\0';

  copyFile("data/uid.txt", "data/copy_uid.txt", "1 query");
  copyFile("data/doc.txt", "data/copy_doc.txt", "query");
  copyFile("data/wakachi.txt", "data/copy_wakachi.txt", query);

  const char *mkwidArgs[] = {"./data/copy_wakachi.txt", "./data/wid.txt"};
  const char *mklblArgs[] = {"./data/wid.txt", "./data/copy_wakachi.txt", "./data/lbl.txt"};
  const char *nnsk5Args[] = {"./data/lbl.txt", "./data/copy_uid.txt", "./data/wid.txt",
                             "./data/copy_doc.txt", "0001", argv[2],
                             "./result/uidk.txt", "./result/lblk.txt"};
  preprocess(mkwidArgs, mklblArgs, nnsk5Args);

  /* 上位文書: グループ番号 説明語 文書番号 */
  snprintf(path, sizeof(path), "%s/top.txt", argv[1]);
  fp = fopen("result/uidk.txt", "r");
  FILE *out = fopen(path, "wb");
  int group, id, category;
  static char word[4096];
  while (fscanf(fp, "%d %4095s %d", &group, word, &id) == 3) {
    fprintf(out, "%d %s %d\n", group, word, id);
    int c;
    while ((c = getc(fp)) != EOF && c != '\n');
  }
  fclose(fp);
  fclose(out);

  for (int g = 0; g < 3; g++) {
    const char *mstArgs[] = {"./result/lblk.txt", "./result/mst.txt"};
    const char *hmlArgs[] = {"./result/lblk.txt", "./result/mst.txt", "1", "./result/hml.txt"};
    const char *knnArgs[] = {"./result/lblk.txt", "./result/knn.txt"};
    generateGraph(mstArgs, knnArgs, hmlArgs, graphs[g]);
    snprintf(graphPath, sizeof(graphPath), "./result/%s.txt", files[g]);
    snprintf(path, sizeof(path), "%s/%s.txt", argv[1], files[g]);
    copyText(graphPath, path);
    for (int l = 0; l < 3; l++) {
      const char *netArgs[] = {graphPath, "./result/uidk.txt", "./result/edge.txt",
                               "./result/node.txt", "./result/category.txt"};
      __real_srand(1);
      generateNetwork(netArgs, layouts[l]);
      /* ノードの座標だけを取り出す */
      snprintf(path, sizeof(path), "%s/%s_%s.txt", argv[1], layouts[l], graphs[g]);
      fp = fopen("result/node.txt", "r");
      out = fopen(path, "wb");
      static char name[4096], doc[4096], color[32];
      double x, y;
      int r;
      while (fscanf(fp, "%d %4095s %d %4095s %4095s %lf %lf %d %31s", &category, word, &id,
                    name, doc, &x, &y, &r, color) == 9)
        fprintf(out, "%f %f\n", x, y);
      fclose(fp);
      fclose(out);
    }
  }
  return 0;
}
