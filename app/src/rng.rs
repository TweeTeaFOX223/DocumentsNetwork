/// Windows(msvcrt)の`rand()`と同じ乱数列を返す線形合同法。
///
/// 元のC版と同じ種から同じ初期配置を作り、座標を直接比較できるようにするために使う。
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// 0以上32767以下の整数を返す。
    pub fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        (self.0 >> 16) & 0x7fff
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msvcrtのrandと同じ列になる() {
        let mut rng = Rng::new(1);
        let values: Vec<u32> = (0..5).map(|_| rng.next()).collect();
        assert_eq!(values, [41, 18467, 6334, 26500, 19169]);
    }
}
