//! Matrices: products, inverses and lenses of random inputs.
use super::*;

pub fn matrix(r: &mut Lcg) -> Mat4 {
    Mat4(std::array::from_fn(|_| std::array::from_fn(|_| r.signed() * 100.0)))
}

pub fn run() {
    let mut r = Lcg(42);
    let (mut product, mut inverse, mut view, mut lens, mut flat) = (H::new(), H::new(), H::new(), H::new(), H::new());
    for _ in 0..1000 {
        let (a, b) = (matrix(&mut r), matrix(&mut r));
        product.floats(a.mul(&b).0.as_flattened());
        inverse.floats(a.inverse().0.as_flattened());
        let eye = [r.signed() * 100.0, 10.0, r.signed() * 100.0];
        let seen = Mat4::look_at(eye, [r.signed(), 0.0, r.signed()], [0.0, 1.0, 0.0]);
        let near = 0.05 + r.unit();
        let far = 100.0 + 1000.0 * r.unit();
        view.floats(seen.0.as_flattened());
        lens.floats(Mat4::perspective(0.3 + r.unit(), 0.5 + 2.0 * r.unit(), near, far).0.as_flattened());
        flat.floats(Mat4::orthographic(-20.0 * r.unit(), 30.0, -10.0, 40.0 * r.unit(), near, far).0.as_flattened());
    }
    product.done("product");
    inverse.done("inverse");
    view.done("view");
    lens.done("lens");
    flat.done("flat");
}
