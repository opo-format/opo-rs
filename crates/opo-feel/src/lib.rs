//! Evaluator for the FEEL subset used by OPO formulas (OPO spec §4.4).
//!
//! OPO formulas are FEEL expressions (OMG DMN) restricted to a listed subset, with numbers as
//! IEEE 754 doubles and a few OPO additions (trigonometry in degrees, unit helpers).
//!
//! ```
//! use opo_feel::{eval_str, Scope, Value};
//!
//! let mut scope = Scope::new();
//! scope.set("width", Value::Number(0.9));
//! let leaves = eval_str("if width >= mm(1200) then 2 else 1", &scope).unwrap();
//! assert_eq!(leaves, Value::Number(1.0));
//! ```
//!
//! Applications add their own functions (for example the recipe operations of spec §4.5) by
//! implementing [`Env::call`].

mod builtins;
pub mod curve;
pub mod curve_fit;
mod error;
mod eval;
pub mod fillet;
mod layout;
mod lexer;
pub mod offset;
mod overlap;
mod parser;
pub mod roof;
pub mod roof_arcs;
mod value;

pub use builtins::is_builtin;
pub use error::Error;
pub use eval::{Env, Scope, eval};
pub use parser::{Expr, Source, free_names, parse};
pub use value::{EPSILON, Foreign, Value};

/// `layout(length, args)` (proposal 0001 §1) with the optional arguments in a context: the
/// `{bays, lines}` result, or `null` for an impossible layout.
pub fn layout(length: f64, args: &Value) -> Value {
    layout::call(&[Value::Number(length), args.clone()]).unwrap_or(Value::Null)
}

/// Parse and evaluate an expression in one step.
///
/// Prefer [`parse`] then [`eval`] when the same expression is evaluated many times.
pub fn eval_str(src: &str, env: &dyn Env) -> Result<Value, Error> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    // The same formulas are evaluated again and again (every wall, every object of a type), so
    // the parsed form is kept for the next time. The table is dropped when it grows big, as
    // for formulas with numbers written into them.
    thread_local! {
        static PARSED: RefCell<HashMap<String, Rc<Expr>>> = RefCell::new(HashMap::new());
    }
    let hit = PARSED.with(|m| m.borrow().get(src).cloned());
    let expr = match hit {
        Some(e) => e,
        None => {
            let e = Rc::new(parse(src)?);
            PARSED.with(|m| {
                let mut m = m.borrow_mut();
                if m.len() >= 20_000 {
                    m.clear();
                }
                m.insert(src.to_owned(), Rc::clone(&e));
            });
            e
        }
    };
    eval(&expr, env)
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn a_formula_kept_for_later_gives_the_value_of_each_scope_and_errors_stay_errors() {
        for (w, want) in [(1.0, 2.0), (3.0, 6.0), (1.0, 2.0)] {
            let mut scope = Scope::new();
            scope.set("w", Value::Number(w));
            assert_eq!(eval_str("w * 2", &scope).unwrap(), Value::Number(want));
        }
        assert!(eval_str("w * ", &Scope::new()).is_err());
        assert!(eval_str("w * ", &Scope::new()).is_err());
    }
}
