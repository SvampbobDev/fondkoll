//! Ridge-regularised linear regression for proxy models.
//!
//! Fits `y ≈ α + Σₖ βₖ·xₖ` by minimising `(1/n)·Σ residual² + λ·‖β‖²`
//! (the intercept is not penalised). The number of proxies is small, so the
//! normal equations are solved directly with a Cholesky factorisation.

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RegressionOptions {
    /// Ridge penalty λ (0 = ordinary least squares).
    pub ridge_lambda: f64,
    /// Fit an intercept α. For daily fund returns an intercept mostly picks up
    /// fees and is usually left out.
    pub intercept: bool,
}

impl Default for RegressionOptions {
    fn default() -> Self {
        RegressionOptions {
            ridge_lambda: 1e-6,
            intercept: false,
        }
    }
}

/// A fitted linear model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinearModel {
    pub intercept: f64,
    pub betas: Vec<f64>,
    /// Coefficient of determination on the fitting sample.
    pub r_squared: f64,
    /// Standard deviation of the residuals (degrees-of-freedom adjusted).
    pub residual_std: f64,
    pub n_obs: usize,
}

impl LinearModel {
    /// Fit on `rows` (one row of `k` regressors per observation) and targets `y`.
    pub fn fit(y: &[f64], rows: &[Vec<f64>], opts: RegressionOptions) -> Result<LinearModel, CoreError> {
        let n = y.len();
        if rows.len() != n {
            return Err(CoreError::LengthMismatch {
                expected: n,
                actual: rows.len(),
            });
        }
        let k = rows.first().map_or(0, Vec::len);
        if k == 0 {
            return Err(CoreError::InsufficientData { needed: 1, got: 0 });
        }
        if let Some(bad) = rows.iter().find(|r| r.len() != k) {
            return Err(CoreError::LengthMismatch {
                expected: k,
                actual: bad.len(),
            });
        }
        let params = k + usize::from(opts.intercept);
        if n <= params {
            return Err(CoreError::InsufficientData {
                needed: params + 1,
                got: n,
            });
        }
        if y.iter().chain(rows.iter().flatten()).any(|v| !v.is_finite()) {
            return Err(CoreError::NonFinite("regression input"));
        }
        if !(opts.ridge_lambda.is_finite() && opts.ridge_lambda >= 0.0) {
            return Err(CoreError::NonFinite("ridge lambda"));
        }

        let nf = n as f64;
        // Centre the data when fitting an intercept, so it is not penalised.
        let y_mean = if opts.intercept {
            y.iter().sum::<f64>() / nf
        } else {
            0.0
        };
        let x_mean: Vec<f64> = (0..k)
            .map(|j| {
                if opts.intercept {
                    rows.iter().map(|r| r[j]).sum::<f64>() / nf
                } else {
                    0.0
                }
            })
            .collect();

        // Normal equations: (XᵀX + nλI) β = Xᵀy on the centred data.
        let mut a = vec![0.0; k * k];
        let mut b = vec![0.0; k];
        for (row, &yi) in rows.iter().zip(y) {
            let yc = yi - y_mean;
            for p in 0..k {
                let xp = row[p] - x_mean[p];
                b[p] += xp * yc;
                for q in 0..=p {
                    a[p * k + q] += xp * (row[q] - x_mean[q]);
                }
            }
        }
        for p in 0..k {
            for q in 0..p {
                a[q * k + p] = a[p * k + q];
            }
            a[p * k + p] += nf * opts.ridge_lambda;
        }
        let betas = cholesky_solve(&mut a, &b, k)?;
        let intercept = y_mean - betas.iter().zip(&x_mean).map(|(b, m)| b * m).sum::<f64>();

        let mut model = LinearModel {
            intercept,
            betas,
            r_squared: 0.0,
            residual_std: 0.0,
            n_obs: n,
        };
        let mut ss_res = 0.0;
        let mut ss_tot = 0.0;
        let y_bar = y.iter().sum::<f64>() / nf;
        for (row, &yi) in rows.iter().zip(y) {
            let e = yi - model.predict(row);
            ss_res += e * e;
            ss_tot += (yi - y_bar) * (yi - y_bar);
        }
        model.r_squared = if ss_tot > 0.0 {
            (1.0 - ss_res / ss_tot).clamp(0.0, 1.0)
        } else {
            0.0
        };
        model.residual_std = (ss_res / (n - params) as f64).sqrt();
        Ok(model)
    }

    /// Predicted value for one row of regressors.
    ///
    /// # Panics
    /// If `x` has a different length than the model's betas.
    pub fn predict(&self, x: &[f64]) -> f64 {
        assert_eq!(x.len(), self.betas.len(), "regressor count mismatch");
        self.intercept + self.betas.iter().zip(x).map(|(b, v)| b * v).sum::<f64>()
    }
}

/// Solve `A x = b` for a symmetric positive-definite `k×k` matrix `A`
/// (row-major, overwritten with its Cholesky factor).
fn cholesky_solve(a: &mut [f64], b: &[f64], k: usize) -> Result<Vec<f64>, CoreError> {
    // Factorise A = L·Lᵀ in place (lower triangle).
    let scale = (0..k)
        .map(|i| a[i * k + i].abs())
        .fold(0.0_f64, f64::max)
        .max(f64::MIN_POSITIVE);
    for j in 0..k {
        let mut d = a[j * k + j];
        for p in 0..j {
            d -= a[j * k + p] * a[j * k + p];
        }
        if d <= scale * 1e-12 {
            return Err(CoreError::Singular);
        }
        let d = d.sqrt();
        a[j * k + j] = d;
        for i in (j + 1)..k {
            let mut s = a[i * k + j];
            for p in 0..j {
                s -= a[i * k + p] * a[j * k + p];
            }
            a[i * k + j] = s / d;
        }
    }
    // Forward substitution L z = b.
    let mut z = vec![0.0; k];
    for i in 0..k {
        let mut s = b[i];
        for p in 0..i {
            s -= a[i * k + p] * z[p];
        }
        z[i] = s / a[i * k + i];
    }
    // Back substitution Lᵀ x = z.
    let mut x = vec![0.0; k];
    for i in (0..k).rev() {
        let mut s = z[i];
        for p in (i + 1)..k {
            s -= a[p * k + i] * x[p];
        }
        x[i] = s / a[i * k + i];
    }
    Ok(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    /// Deterministic pseudo-random numbers in [-0.02, 0.02] (no rand dependency).
    fn noise(seed: &mut u64) -> f64 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.04
    }

    #[test]
    fn recovers_exact_betas() {
        let mut seed = 42;
        let rows: Vec<Vec<f64>> = (0..200).map(|_| vec![noise(&mut seed), noise(&mut seed)]).collect();
        let y: Vec<f64> = rows.iter().map(|r| 0.7 * r[0] + 0.25 * r[1]).collect();
        let m = LinearModel::fit(
            &y,
            &rows,
            RegressionOptions {
                ridge_lambda: 0.0,
                intercept: false,
            },
        )
        .unwrap();
        assert_relative_eq!(m.betas[0], 0.7, epsilon = 1e-10);
        assert_relative_eq!(m.betas[1], 0.25, epsilon = 1e-10);
        assert_relative_eq!(m.r_squared, 1.0, epsilon = 1e-10);
        assert!(m.residual_std < 1e-12);
        assert_eq!(m.n_obs, 200);
    }

    #[test]
    fn fits_intercept_when_asked() {
        let mut seed = 7;
        let rows: Vec<Vec<f64>> = (0..100).map(|_| vec![noise(&mut seed)]).collect();
        let y: Vec<f64> = rows.iter().map(|r| 0.001 + 1.1 * r[0]).collect();
        let m = LinearModel::fit(
            &y,
            &rows,
            RegressionOptions {
                ridge_lambda: 0.0,
                intercept: true,
            },
        )
        .unwrap();
        assert_relative_eq!(m.intercept, 0.001, epsilon = 1e-10);
        assert_relative_eq!(m.betas[0], 1.1, epsilon = 1e-10);
        assert_relative_eq!(m.predict(&[0.01]), 0.001 + 0.011, epsilon = 1e-10);
    }

    #[test]
    fn noisy_fit_is_close_and_reports_residuals() {
        let mut seed = 1;
        let rows: Vec<Vec<f64>> = (0..500).map(|_| vec![noise(&mut seed)]).collect();
        let y: Vec<f64> = rows.iter().map(|r| 0.9 * r[0] + 0.25 * noise(&mut seed)).collect();
        let m = LinearModel::fit(&y, &rows, RegressionOptions::default()).unwrap();
        assert!((m.betas[0] - 0.9).abs() < 0.05, "beta {}", m.betas[0]);
        assert!(m.r_squared > 0.8 && m.r_squared < 1.0);
        assert!(m.residual_std > 0.0);
    }

    #[test]
    fn ridge_handles_collinear_proxies() {
        // Two identical proxies: OLS is singular, ridge splits the beta.
        let mut seed = 3;
        let rows: Vec<Vec<f64>> = (0..100)
            .map(|_| {
                let v = noise(&mut seed);
                vec![v, v]
            })
            .collect();
        let y: Vec<f64> = rows.iter().map(|r| r[0]).collect();
        let ols = LinearModel::fit(
            &y,
            &rows,
            RegressionOptions {
                ridge_lambda: 0.0,
                intercept: false,
            },
        );
        assert_eq!(ols.unwrap_err(), CoreError::Singular);
        let ridge = LinearModel::fit(
            &y,
            &rows,
            RegressionOptions {
                ridge_lambda: 1e-6,
                intercept: false,
            },
        )
        .unwrap();
        assert_relative_eq!(ridge.betas[0], ridge.betas[1], epsilon = 1e-9);
        assert_relative_eq!(ridge.betas[0] + ridge.betas[1], 1.0, epsilon = 1e-2);
    }

    #[test]
    fn ridge_shrinks_towards_zero() {
        let mut seed = 9;
        let rows: Vec<Vec<f64>> = (0..100).map(|_| vec![noise(&mut seed)]).collect();
        let y: Vec<f64> = rows.iter().map(|r| r[0]).collect();
        let small = LinearModel::fit(
            &y,
            &rows,
            RegressionOptions {
                ridge_lambda: 0.0,
                intercept: false,
            },
        )
        .unwrap();
        let big = LinearModel::fit(
            &y,
            &rows,
            RegressionOptions {
                ridge_lambda: 1e-3,
                intercept: false,
            },
        )
        .unwrap();
        assert!(big.betas[0] < small.betas[0]);
        assert!(big.betas[0] > 0.0);
    }

    #[test]
    fn input_validation() {
        // One proxy plus an intercept needs at least three observations.
        let rows = vec![vec![0.1], vec![0.2]];
        assert!(matches!(
            LinearModel::fit(
                &[0.1, 0.2],
                &rows,
                RegressionOptions {
                    ridge_lambda: 0.0,
                    intercept: true
                }
            ),
            Err(CoreError::InsufficientData { needed: 3, got: 2 })
        ));
        assert!(matches!(
            LinearModel::fit(&[0.1], &rows, RegressionOptions::default()),
            Err(CoreError::LengthMismatch { .. })
        ));
        let rows = vec![vec![0.1], vec![f64::NAN], vec![0.3]];
        assert!(matches!(
            LinearModel::fit(&[0.1, 0.2, 0.3], &rows, RegressionOptions::default()),
            Err(CoreError::NonFinite(_))
        ));
        let ragged = vec![vec![0.1], vec![0.2, 0.3], vec![0.3]];
        assert!(matches!(
            LinearModel::fit(&[0.1, 0.2, 0.3], &ragged, RegressionOptions::default()),
            Err(CoreError::LengthMismatch { .. })
        ));
    }
}
