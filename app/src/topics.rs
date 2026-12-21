//! 地図の文書を話題に自動で分け、名前を付ける(おまけの機能)。
//!
//! 地図のグラフをLeiden法(Traagら 2019)で分け、各まとまりに特徴的な単語をc-TF-IDF
//! (Grootendorst 2022)で選んで名前にする。

use std::collections::{HashMap, HashSet, VecDeque};

use crate::overview::Corpus;
use crate::rng::Rng;
use crate::search::Index;
use crate::tokenizer::Tokenizer;

/// 名前を付ける話題の上限。残りの小さな話題は「その他」にまとめる
const MAX_TOPICS: usize = 20;
/// 話題とみなす文書数の下限
const MIN_DOCUMENTS: usize = 3;
/// 名前に使う単語の数
const NAME_WORDS: usize = 3;
/// 名前に使う単語の条件。その話題で単語を含む文書の割合が、全体での割合の何倍より大きいか。
/// 「日」「人」のように、どの話題にも同じくらい出る単語を除く
const DISTINCTIVE: f64 = 1.5;
/// モジュラリティの解像度を下げる回数の上限と、1回に掛ける値。1が元の定義で、小さいほど大きくまとまる
const RESOLUTION_STEPS: usize = 20;
const RESOLUTION_FACTOR: f64 = 0.8;
/// 分割を繰り返す回数の上限。通常は数回で変化がなくなる
const MAX_LEVELS: usize = 50;
const SEED: u32 = 1;

pub struct Topics {
    /// 文書ごとの話題の番号。文書の多い話題から順に0から振る
    pub groups: Vec<usize>,
    /// 話題の名前。「その他」がある場合は最後に並ぶ
    pub names: Vec<String>,
}

impl Topics {
    pub fn build(corpus: &Corpus, index: &Index, tokenizer: &Tokenizer) -> Self {
        let mut graph = Network { neighbors: vec![Vec::new(); corpus.graph.len()], loops: vec![0.0; corpus.graph.len()] };
        for (&(i, j), &weight) in corpus.edges.iter().zip(&corpus.weights) {
            // 似ている文書がなく、全体をつなぐためだけに加えた線は使わない
            if weight > 0.0 {
                graph.neighbors[i].push((j, weight));
                graph.neighbors[j].push((i, weight));
            }
        }
        // 名前を付けられる数に収まるまで、大きなまとまりにする
        let mut resolution = 1.0;
        let mut communities = leiden(&graph, resolution);
        for _ in 0..RESOLUTION_STEPS {
            if communities.iter().collect::<HashSet<_>>().len() <= MAX_TOPICS {
                break;
            }
            resolution *= RESOLUTION_FACTOR;
            communities = leiden(&graph, resolution);
        }

        let mut sizes: HashMap<usize, usize> = HashMap::new();
        communities.iter().for_each(|&c| *sizes.entry(c).or_default() += 1);
        let mut order: Vec<(usize, usize)> = sizes.into_iter().filter(|&(_, size)| size >= MIN_DOCUMENTS).collect();
        order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        order.truncate(MAX_TOPICS);
        let position: HashMap<usize, usize> = order.iter().enumerate().map(|(i, &(c, _))| (c, i)).collect();
        let groups: Vec<usize> =
            communities.iter().map(|c| position.get(c).copied().unwrap_or(order.len())).collect();
        let mut names = names(&groups, order.len(), index, tokenizer);
        if groups.contains(&order.len()) {
            names.push("その他".to_owned());
        }
        Self { groups, names }
    }
}

/// 話題ごとに、c-TF-IDFの大きい名詞をつないで名前にする。
///
/// c-TF-IDFは、話題に属する文書をつないだ1つの文書での回数 × ln(1 + 話題あたりの平均の単語数 ÷ 全体での回数)。
fn names(groups: &[usize], topics: usize, index: &Index, tokenizer: &Tokenizer) -> Vec<String> {
    let words = index.words();
    let mut total = vec![0.0; words.len()];
    let mut frequency = vec![0.0; words.len()];
    let mut sizes = vec![0.0; topics];
    // 話題ごとの、単語の回数と、単語を含む文書の数
    let mut counts: Vec<HashMap<u32, (f64, f64)>> = vec![HashMap::new(); topics];
    for (document, &group) in index.counts().iter().zip(groups) {
        if group < topics {
            sizes[group] += 1.0;
        }
        for &(term, count) in document {
            total[term as usize] += count;
            frequency[term as usize] += 1.0;
            if group < topics {
                let entry = counts[group].entry(term).or_default();
                entry.0 += count;
                entry.1 += 1.0;
            }
        }
    }
    let documents = groups.len() as f64;
    let average = total.iter().sum::<f64>() / topics.max(1) as f64;
    counts
        .into_iter()
        .enumerate()
        .map(|(i, counts)| {
            let mut scores: Vec<(u32, f64)> = counts
                .into_iter()
                .filter(|&(term, (_, containing))| {
                    // 話題が1つだけのときは、比べる相手がないためすべて使う
                    topics < 2 || containing / sizes[i] > DISTINCTIVE * frequency[term as usize] / documents
                })
                .map(|(term, (count, _))| (term, count * (1.0 + average / total[term as usize]).ln()))
                .collect();
            scores.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            // 「中」「氏」のような1文字の単語は意味が分かりにくいため、2文字以上の単語が足りないときだけ使う
            let candidates = || scores.iter().map(|&(term, _)| words[term as usize].as_str());
            let is_long = |word: &&str| word.chars().count() >= 2;
            let name: Vec<&str> = candidates()
                .filter(is_long)
                .chain(candidates().filter(|word| !is_long(word)))
                .filter(|word| tokenizer.is_topic_word(word))
                .take(NAME_WORDS)
                .collect();
            if name.is_empty() { format!("話題{}", i + 1) } else { name.join("・") }
        })
        .collect()
}

/// 重み付きの無向グラフ。
struct Network {
    neighbors: Vec<Vec<(usize, f64)>>,
    /// まとめた頂点の内側にある線の重みの合計
    loops: Vec<f64>,
}

impl Network {
    fn len(&self) -> usize {
        self.neighbors.len()
    }

    /// 頂点につながる線の重みの合計。内側の線は両端で数える。
    fn strengths(&self) -> Vec<f64> {
        self.neighbors
            .iter()
            .zip(&self.loops)
            .map(|(row, inner)| row.iter().map(|&(_, w)| w).sum::<f64>() + 2.0 * inner)
            .collect()
    }

    /// 同じまとまりの頂点を1つの頂点にする。`communities`の番号は0から隙間なく並ぶこと。
    fn aggregate(&self, communities: &[usize], count: usize) -> Self {
        let mut rows: Vec<HashMap<usize, f64>> = vec![HashMap::new(); count];
        let mut loops = vec![0.0; count];
        for (i, row) in self.neighbors.iter().enumerate() {
            loops[communities[i]] += self.loops[i];
            for &(j, weight) in row {
                if communities[i] != communities[j] {
                    *rows[communities[i]].entry(communities[j]).or_default() += weight;
                } else if i < j {
                    loops[communities[i]] += weight;
                }
            }
        }
        let neighbors = rows
            .into_iter()
            .map(|row| {
                // 実行のたびに結果が変わらないように、順番をそろえる
                let mut row: Vec<_> = row.into_iter().collect();
                row.sort_unstable_by_key(|&(j, _)| j);
                row
            })
            .collect();
        Self { neighbors, loops }
    }
}

/// モジュラリティが大きくなるように頂点を分け、頂点ごとのまとまりの番号を返す。
///
/// 元の論文は、細分化のときの合併先を確率で選ぶ。ここでは毎回同じ結果にするため、
/// 増加量が最大の合併先を選ぶ。どのまとまりも内側でつながる性質は変わらない。
fn leiden(graph: &Network, resolution: f64) -> Vec<usize> {
    let mut graph = Network { neighbors: graph.neighbors.clone(), loops: graph.loops.clone() };
    let mut rng = Rng::new(SEED);
    // 元の頂点が、今のグラフのどの頂点に含まれるか
    let mut member: Vec<usize> = (0..graph.len()).collect();
    let mut communities: Vec<usize> = (0..graph.len()).collect();
    for _ in 0..MAX_LEVELS {
        move_nodes(&graph, &mut communities, resolution, &mut rng);
        let kinds: HashSet<usize> = communities.iter().copied().collect();
        if kinds.len() == graph.len() {
            break;
        }
        let mut refined = refine(&graph, &communities, resolution, &mut rng);
        let count = renumber(&mut refined);
        if count == graph.len() {
            // 細分化で1つも合併できなければ、これ以上は変わらない
            break;
        }
        let mut next = vec![0; count];
        for (&r, &c) in refined.iter().zip(&communities) {
            next[r] = c;
        }
        member.iter_mut().for_each(|m| *m = refined[*m]);
        graph = graph.aggregate(&refined, count);
        renumber(&mut next);
        communities = next;
    }
    member.into_iter().map(|m| communities[m]).collect()
}

fn renumber(values: &mut [usize]) -> usize {
    let mut ids: HashMap<usize, usize> = HashMap::new();
    for value in values {
        let next = ids.len();
        *value = *ids.entry(*value).or_insert(next);
    }
    ids.len()
}

fn shuffled(n: usize, rng: &mut Rng) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        // 乱数は15ビットなので、2つをつないで大きな範囲から選ぶ
        order.swap(i, ((rng.next() << 15 | rng.next()) as usize) % (i + 1));
    }
    order
}

/// 頂点を、モジュラリティが最も大きくなる隣のまとまりへ移す。移った頂点の周りだけを調べ直す。
fn move_nodes(graph: &Network, communities: &mut [usize], resolution: f64, rng: &mut Rng) {
    let n = graph.len();
    let strengths = graph.strengths();
    let twice: f64 = strengths.iter().sum();
    if twice <= 0.0 {
        return;
    }
    let mut totals = vec![0.0; n];
    for (&c, s) in communities.iter().zip(&strengths) {
        totals[c] += s;
    }
    let mut queue: VecDeque<usize> = shuffled(n, rng).into();
    let mut waiting = vec![true; n];
    let mut links = vec![0.0; n];
    while let Some(i) = queue.pop_front() {
        waiting[i] = false;
        let current = communities[i];
        let mut nearby = vec![current];
        for &(j, weight) in &graph.neighbors[i] {
            let c = communities[j];
            if links[c] == 0.0 && c != current {
                nearby.push(c);
            }
            links[c] += weight;
        }
        totals[current] -= strengths[i];
        let gain = |c: usize| links[c] - resolution * strengths[i] * totals[c] / twice;
        let mut best = (current, gain(current));
        for &c in &nearby[1..] {
            let value = gain(c);
            // 丸め誤差で行き来し続けないように、わずかな差では移さない
            if value > best.1 + 1e-10 {
                best = (c, value);
            }
        }
        nearby.iter().for_each(|&c| links[c] = 0.0);
        totals[best.0] += strengths[i];
        if best.0 != current {
            communities[i] = best.0;
            for &(j, _) in &graph.neighbors[i] {
                if communities[j] != best.0 && !waiting[j] {
                    waiting[j] = true;
                    queue.push_back(j);
                }
            }
        }
    }
}

/// 各まとまりの中で、頂点を1つずつの状態から合併し直す。つながりの弱いまとまりは、ここで分かれる。
fn refine(graph: &Network, communities: &[usize], resolution: f64, rng: &mut Rng) -> Vec<usize> {
    let n = graph.len();
    let strengths = graph.strengths();
    let twice: f64 = strengths.iter().sum();
    let mut outer = vec![0.0; n];
    for (&c, s) in communities.iter().zip(&strengths) {
        outer[c] += s;
    }
    let mut refined: Vec<usize> = (0..n).collect();
    let mut totals = strengths.clone();
    let mut sizes = vec![1; n];
    // 細分化したまとまりから、同じ元のまとまりの残りへ向かう線の重み
    let mut outward: Vec<f64> = (0..n)
        .map(|i| graph.neighbors[i].iter().filter(|&&(j, _)| communities[j] == communities[i]).map(|&(_, w)| w).sum())
        .collect();
    let connected = |outward: f64, total: f64, outer: f64| {
        outward + 1e-10 >= resolution * total * (outer - total) / twice
    };
    let mut links = vec![0.0; n];
    for i in shuffled(n, rng) {
        let whole = outer[communities[i]];
        if sizes[refined[i]] != 1 || !connected(outward[i], strengths[i], whole) {
            continue;
        }
        let mut nearby = Vec::new();
        for &(j, weight) in &graph.neighbors[i] {
            if communities[j] == communities[i] {
                if links[refined[j]] == 0.0 {
                    nearby.push(refined[j]);
                }
                links[refined[j]] += weight;
            }
        }
        let mut best = (i, 0.0);
        for &c in &nearby {
            let gain = links[c] - resolution * strengths[i] * totals[c] / twice;
            if gain > best.1 && connected(outward[c], totals[c], whole) {
                best = (c, gain);
            }
        }
        let link = links[best.0];
        nearby.iter().for_each(|&c| links[c] = 0.0);
        let own = refined[i];
        if best.0 != own && best.1 > 0.0 {
            let target = best.0;
            refined[i] = target;
            sizes[own] = 0;
            sizes[target] += 1;
            totals[own] = 0.0;
            totals[target] += strengths[i];
            outward[target] += outward[own] - 2.0 * link;
        }
    }
    refined
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(n: usize, edges: &[(usize, usize)]) -> Network {
        let mut graph = Network { neighbors: vec![Vec::new(); n], loops: vec![0.0; n] };
        for &(i, j) in edges {
            graph.neighbors[i].push((j, 1.0));
            graph.neighbors[j].push((i, 1.0));
        }
        graph
    }

    /// 内側がすべてつながる`size`個の頂点のまとまりを、1本の線で輪につなぐ。
    fn ring(cliques: usize, size: usize) -> Vec<(usize, usize)> {
        let mut edges = Vec::new();
        for c in 0..cliques {
            for i in 0..size {
                edges.extend((i + 1..size).map(|j| (c * size + i, c * size + j)));
            }
            edges.push((c * size, (c + 1) % cliques * size + 1));
        }
        edges
    }

    #[test]
    fn 密につながった頂点を同じまとまりにする() {
        let communities = leiden(&network(40, &ring(8, 5)), 1.0);
        for clique in communities.chunks(5) {
            assert!(clique.iter().all(|c| c == &clique[0]), "{communities:?}");
        }
        assert_eq!(communities.iter().collect::<HashSet<_>>().len(), 8);
    }

    #[test]
    fn どのまとまりも内側でつながり毎回同じ結果になる() {
        let mut rng = Rng::new(7);
        let edges: HashSet<(usize, usize)> = (0..900)
            .map(|_| (rng.next() as usize % 400, rng.next() as usize % 400))
            .filter(|(i, j)| i < j)
            .collect();
        let mut edges: Vec<_> = edges.into_iter().collect();
        edges.sort_unstable();
        let communities = leiden(&network(400, &edges), 1.0);
        assert_eq!(communities, leiden(&network(400, &edges), 1.0));
        for &community in &communities.iter().copied().collect::<HashSet<_>>() {
            let members: Vec<usize> = (0..400).filter(|&i| communities[i] == community).collect();
            let mut seen = HashSet::from([members[0]]);
            let mut stack = vec![members[0]];
            while let Some(i) = stack.pop() {
                for &(a, b) in &edges {
                    let next = if a == i { b } else if b == i { a } else { continue };
                    if communities[next] == community && seen.insert(next) {
                        stack.push(next);
                    }
                }
            }
            assert_eq!(seen.len(), members.len(), "まとまり{community}がつながっていない");
        }
    }

    #[test]
    fn 話題ごとに特徴的な名詞で名前を付ける() {
        let texts: Vec<String> = (0..40)
            .map(|i| match i % 2 {
                0 => format!("野球 の 試合 で 選手 が 走る 日 番号{}", i / 8),
                _ => format!("料理 の 野菜 を 切る 日 番号{}", i / 8),
            })
            .collect();
        let index = Index::new(texts.iter().map(String::as_str));
        let names: Vec<String> = (0..40).map(|i| format!("{i}.txt")).collect();
        let corpus = Corpus::build(&index, crate::overview::Labels { names: &names, categories: None });
        let topics = Topics::build(&corpus, &index, &Tokenizer::new().unwrap());
        assert_eq!(topics.groups.len(), 40);
        for (i, &group) in topics.groups.iter().enumerate() {
            let expected = if i % 2 == 0 { "野球" } else { "料理" };
            let name = &topics.names[group];
            assert!(name.contains(expected) && !name.contains('日') && !name.contains('の'), "{name}");
        }
    }

    #[test]
    fn 線がなくても動く() {
        assert_eq!(leiden(&network(3, &[]), 1.0), [0, 1, 2]);
        assert!(leiden(&network(0, &[]), 1.0).is_empty());
    }
}
