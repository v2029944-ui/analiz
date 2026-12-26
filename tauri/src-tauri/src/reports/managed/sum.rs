//! Add the imported binary64 values exactly and round once. Workbook row
//! order and source ID order must give the same total. Each finite number
//! is an integer multiple of 2^-1074. The maximum bit is 2097. Even with
//! 2^64 terms, 34 words per sign suffice. No allocation per row.
use super::Result;

pub(super) const RANGE: &str =
    "Число вне диапазона расчёта. Проверьте значения в книге и коэффициент.";
type Words = [u64; 34];

#[derive(Clone)]
pub(super) struct Sum {
    positive: Words,
    negative: Words,
    pub count: usize,
}

impl Default for Sum {
    fn default() -> Self {
        Self { positive: [0; 34], negative: [0; 34], count: 0 }
    }
}

impl Sum {
    pub fn push(&mut self, x: f64) -> Result<()> {
        if !x.is_finite() { return Err(RANGE.into()); }
        self.count = self.count.checked_add(1).ok_or(RANGE)?;
        let bits = x.to_bits();
        let words = if x.is_sign_negative() { &mut self.negative } else { &mut self.positive };
        let exponent = ((bits >> 52) & 2047) as usize;
        let mantissa = (bits & ((1 << 52) - 1)) | (u64::from(exponent != 0) << 52);
        let start = exponent.saturating_sub(1);
        let mut index = start / 64;
        let mut carry = u128::from(mantissa) << (start % 64);
        while carry != 0 {
            let dst = words.get_mut(index).ok_or(RANGE)?;
            carry += u128::from(*dst);
            *dst = carry as u64;
            carry >>= 64;
            index += 1;
        }
        Ok(())
    }

    pub fn total(&self) -> Result<Option<f64>> {
        if self.count == 0 { return Ok(None); }
        let negative = self.negative.iter().rev().gt(self.positive.iter().rev());
        let (mut size, smaller) = if negative {
            (self.negative, &self.positive)
        } else {
            (self.positive, &self.negative)
        };
        let mut borrow = false;
        for (dst, &value) in size.iter_mut().zip(smaller) {
            (*dst, borrow) = dst.borrowing_sub(value, borrow);
        }
        let Some(last) = size.iter().rposition(|&word| word != 0) else { return Ok(Some(0.0)) };
        let top = last * 64 + 63 - size[last].leading_zeros() as usize;
        if top > 2097 { return Err(RANGE.into()); }
        let shift = top.saturating_sub(52);
        let first = shift / 64;
        let window = u128::from(size[first]) | (u128::from(size[first + 1]) << 64);
        let mut significant = (window >> (shift % 64)) as u64;
        if shift > 0 {
            // Round to nearest, ties to even. Include every discarded bit,
            // including those below the word containing the halfway bit.
            let word = (shift - 1) / 64;
            let half = 1u64 << ((shift - 1) % 64);
            let lower = size[word] & (half - 1) != 0 || size[..word].iter().any(|&v| v != 0);
            if size[word] & half != 0 && (lower || significant & 1 != 0) {
                significant += 1;
            }
        }
        // The leading bit supplies the missing bias of one for normal values.
        // A carry out of the significand naturally advances the exponent.
        let bits = (u64::from(negative) << 63) | (((shift as u64) << 52) + significant);
        let result = f64::from_bits(bits);
        if !result.is_finite() { return Err(RANGE.into()); }
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(values: &[f64]) -> Result<Option<f64>> {
        let mut total = Sum::default();
        for &v in values { total.push(v)?; }
        total.total()
    }

    #[test]
    fn subnormals_ties_carry_sign_and_range() {
        let small = f64::from_bits(1);
        let half = f64::EPSILON / 2.;
        assert_eq!(add(&[]).unwrap(), None);
        for (terms, limit) in [
            (vec![small, small], f64::from_bits(2)),
            (vec![small, f64::from_bits((1u64 << 52) - 1)], f64::MIN_POSITIVE),
            (vec![1., half], 1.),
            (vec![1., half, small], 1. + f64::EPSILON),
            (vec![1., f64::EPSILON, half], 1. + 2. * f64::EPSILON),
            (vec![2. - f64::EPSILON, half], 2.),
            (vec![f64::MAX, f64::MAX, -f64::MAX], f64::MAX),
            (vec![1e200, small, -1e200], small),
            (vec![1e40, 1e20, -1e40, -1e20, 1.], 1.),
            (vec![0., -0.], 0.),
        ] {
            for sign in [1., -1.] {
                let mut xs = terms.iter().map(|v|sign*v).collect::<Vec<_>>();
                for _ in 0..xs.len() {
                    assert_eq!(add(&xs).unwrap(), Some(sign * limit));
                    xs.rotate_left(1);
                }
            }
        }
        assert!(add(&[f64::INFINITY]).is_err());
        assert!(add(&[f64::MAX, f64::MAX]).is_err());
    }
}
