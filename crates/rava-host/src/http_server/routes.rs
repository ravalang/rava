//! Pure route selection. Names stay in the caller; the host returns the selected index.
use super::{Response, ServerIssue, wire};
use crate::http_policy::Method;

#[derive(Clone, Debug)]
enum Segment {
    Literal(String),
    Parameter(String),
}
#[derive(Clone, Debug)]
struct Route {
    method: Method,
    segments: Vec<Segment>,
    literals: usize,
}
#[derive(Clone, Debug)]
pub struct Routes(Vec<Route>);
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Routed {
    Matched {
        index: usize,
        parameters: Vec<(String, String)>,
    },
    Respond(Response),
}

impl Routes {
    pub fn new(routes: &[(Method, String)]) -> Result<Self, ServerIssue> {
        let mut parsed: Vec<Route> = Vec::new();
        for (method, path) in routes {
            if !path.starts_with('/') || path.contains(['?', '#']) {
                return Err(ServerIssue::InvalidRoutes);
            }
            let mut parameters = Vec::new();
            let mut segments = Vec::new();
            let mut literals = 0;
            for segment in path[1..].split('/') {
                if let Some(parameter) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
                {
                    if parameter.is_empty()
                        || parameter
                            .chars()
                            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '{' | '}'))
                        || parameters.contains(&parameter)
                    {
                        return Err(ServerIssue::InvalidRoutes);
                    }
                    parameters.push(parameter);
                    segments.push(Segment::Parameter(parameter.into()));
                } else {
                    if segment.contains(['{', '}']) {
                        return Err(ServerIssue::InvalidRoutes);
                    }
                    segments.push(Segment::Literal(
                        wire::component(segment, false).map_err(|_| ServerIssue::InvalidRoutes)?,
                    ));
                    literals += 1;
                }
            }
            for existing in &parsed {
                let overlaps = existing.segments.len() == segments.len()
                    && existing
                        .segments
                        .iter()
                        .zip(&segments)
                        .all(|(a, b)| match (a, b) {
                            (Segment::Literal(a), Segment::Literal(b)) => a == b,
                            _ => true,
                        });
                if existing.method == *method && existing.literals == literals && overlaps {
                    return Err(ServerIssue::InvalidRoutes);
                }
            }
            parsed.push(Route {
                method: *method,
                segments,
                literals,
            });
        }
        Ok(Self(parsed))
    }

    pub fn select(&self, method: Method, encoded_path: &str) -> Result<Routed, ServerIssue> {
        let path = encoded_path
            .strip_prefix('/')
            .ok_or(ServerIssue::InvalidRequest)?;
        let segments = path
            .split('/')
            .map(|s| wire::component(s, false))
            .collect::<Result<Vec<_>, _>>()?;
        let matches = |route: &Route| {
            route.segments.len() == segments.len()
                && route
                    .segments
                    .iter()
                    .zip(&segments)
                    .all(|(pattern, value)| match pattern {
                        Segment::Literal(literal) => literal == value,
                        Segment::Parameter(_) => true,
                    })
        };
        // Method selection follows path specificity. A literal resource with another method
        // returns 405 rather than falling through to a less specific parameter resource.
        let Some(specificity) = self
            .0
            .iter()
            .filter(|r| matches(r))
            .map(|r| r.literals)
            .max()
        else {
            return Ok(Routed::Respond(Response::empty(404)));
        };
        let matching = || {
            self.0
                .iter()
                .enumerate()
                .filter(|(_, r)| r.literals == specificity && matches(r))
        };
        let chosen = matching().find(|(_, r)| r.method == method).or_else(|| {
            (method == Method::Head)
                .then(|| matching().find(|(_, r)| r.method == Method::Get))
                .flatten()
        });
        if let Some((index, route)) = chosen {
            let parameters = route
                .segments
                .iter()
                .zip(segments)
                .filter_map(|(segment, value)| {
                    if let Segment::Parameter(name) = segment {
                        Some((name.clone(), value))
                    } else {
                        None
                    }
                })
                .collect();
            return Ok(Routed::Matched { index, parameters });
        }
        let mut allowed = Method::ALL
            .into_iter()
            .filter(|m| {
                *m == Method::Options
                    || matching().any(|(_, r)| {
                        r.method == *m || *m == Method::Head && r.method == Method::Get
                    })
            })
            .map(|m| m.name())
            .collect::<Vec<_>>();
        allowed.sort_unstable();
        Ok(Routed::Respond(Response {
            status: if method == Method::Options { 204 } else { 405 },
            headers: vec![("allow".into(), allowed.join(", ").into_bytes())],
            body: vec![],
            compress: false,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parameters_decode_once_and_preserve_encoded_slashes_empty_and_unicode() {
        let routes = Routes::new(&[
            (Method::Get, "/items/{id}".into()),
            (Method::Get, "/items/new".into()),
        ])
        .unwrap();
        assert_eq!(
            routes.select(Method::Get, "/items/a%2Fb").unwrap(),
            Routed::Matched {
                index: 0,
                parameters: vec![("id".into(), "a/b".into())]
            }
        );
        assert_eq!(
            routes.select(Method::Get, "/items/%252F").unwrap(),
            Routed::Matched {
                index: 0,
                parameters: vec![("id".into(), "%2F".into())]
            }
        );
        assert_eq!(
            routes.select(Method::Get, "/items/new").unwrap(),
            Routed::Matched {
                index: 1,
                parameters: vec![]
            }
        );
        assert_eq!(
            routes.select(Method::Get, "/items/").unwrap(),
            Routed::Matched {
                index: 0,
                parameters: vec![("id".into(), "".into())]
            }
        );
        assert_eq!(
            routes.select(Method::Get, "/items/%ff"),
            Err(ServerIssue::InvalidRequest)
        );
    }
    #[test]
    fn ambiguity_is_rejected_but_methods_and_distinct_shapes_are_available() {
        for paths in [["/a/{x}", "/{y}/b"], ["/{x}", "/{y}"], ["/x/%61", "/x/a"]] {
            assert!(Routes::new(&paths.map(|s| (Method::Get, s.into()))).is_err());
        }
        assert!(Routes::new(&[(Method::Get, "/{x}/{x}".into())]).is_err());
        assert!(
            Routes::new(&[(Method::Get, "/{x}".into()), (Method::Post, "/{x}".into())]).is_ok()
        );
    }
    #[test]
    fn head_options_method_mismatch_and_trailing_slash_are_explicit() {
        let routes = Routes::new(&[
            (Method::Get, "/".into()),
            (Method::Get, "/x".into()),
            (Method::Head, "/x".into()),
        ])
        .unwrap();
        assert_eq!(
            routes.select(Method::Head, "/").unwrap(),
            Routed::Matched {
                index: 0,
                parameters: vec![]
            }
        );
        assert_eq!(
            routes.select(Method::Head, "/x").unwrap(),
            Routed::Matched {
                index: 2,
                parameters: vec![]
            }
        );
        for (method, status) in [(Method::Post, 405), (Method::Options, 204)] {
            let Routed::Respond(response) = routes.select(method, "/x").unwrap() else {
                panic!()
            };
            assert_eq!(response.status, status);
            assert_eq!(response.headers[0].1, b"GET, HEAD, OPTIONS");
        }
        assert_eq!(
            routes.select(Method::Get, "/x/").unwrap(),
            Routed::Respond(Response::empty(404))
        );
    }
}
