#![no_std]

mod service_order;

use core::mem::size_of;

const ITEMS: usize = 12;
const DEPS: usize = 6;
const VERSION: u32 = 1;
const REQUIRED: u32 = 1;
const OPTIONAL: u32 = 2;
const OK: u32 = 0;
const BAD_VERSION: u32 = 1;
const INVALID: u32 = 2;
const LIMIT: u32 = 3;
const DUPLICATE: u32 = 4;
const MISSING: u32 = 5;
const CYCLE: u32 = 6;

#[repr(C)]
struct Dep { id: u32, kind: u32 }
impl Dep {
    fn empty(&self) -> bool { self.id == 0 && self.kind == 0 }
}
#[repr(C)]
struct Spec { id: u32, count: u32, deps: [Dep; DEPS] }
impl Spec {
    fn empty(&self) -> bool { self.id == 0 && self.count == 0 && self.deps.iter().all(Dep::empty) }
}
#[repr(C)]
pub struct Proposal {
    version: u32,
    size: u32,
    count: u32,
    reserved: u32,
    services: [Spec; ITEMS],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Step { id: u32, optional_gap: u32 }
const NO_STEP: Step = Step { id: 0, optional_gap: 0 };
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Plan {
    status: u32,
    service: u32,
    dependency: u32,
    count: u32,
    start: [Step; ITEMS],
    stop: [u32; ITEMS],
}
const _: () = assert!(ITEMS <= u16::BITS as usize &&
    size_of::<Proposal>() == 688 && size_of::<Plan>() == 160);

impl Plan {
    const fn new(status: u32, service: u32, dependency: u32) -> Self {
        Self { status, service, dependency, count: 0, start: [NO_STEP; ITEMS], stop: [0; ITEMS] }
    }
}
struct Failure { status: u32, service: u32, dependency: u32 }
fn err(status: u32, service: u32, dependency: u32) -> Failure {
    Failure { status, service, dependency }
}

#[derive(Clone, Copy)]
struct Node { id: u32, needs: u16, gap: u32 }
const NO_NODE: Node = Node { id: 0, needs: 0, gap: 0 };

fn bit(i: usize) -> u16 { 1u16.wrapping_shl(i as u32) }
fn gap(a: u32, b: u32) -> u32 {
    if a == 0 { b } else if b == 0 { a } else { a.min(b) }
}

fn graph(input: &Proposal) -> Result<([Node; ITEMS], usize), Failure> {
    if input.version != VERSION { return Err(err(BAD_VERSION, 0, 0)); }
    if input.size as usize != size_of::<Proposal>() || input.reserved != 0 {
        return Err(err(INVALID, 0, 0));
    }
    let n = input.count as usize;
    let Some((services, tail)) = input.services.split_at_checked(n) else {
        return Err(err(LIMIT, 0, 0));
    };
    if let Some(bad) = tail.iter().find(|s| !s.empty()) { return Err(err(INVALID, bad.id, 0)); }
    let mut nodes = [NO_NODE; ITEMS];
    for (i, service) in services.iter().enumerate() {
        let id = service.id;
        if id == 0 { return Err(err(INVALID, id, 0)); }
        if services.iter().take(i).any(|s| s.id == id) { return Err(err(DUPLICATE, id, 0)); }
        let Some((deps, tail)) = service.deps.split_at_checked(service.count as usize) else {
            return Err(err(LIMIT, id, 0));
        };
        if let Some(bad) = tail.iter().find(|d| !d.empty()) {
            return Err(err(INVALID, id, bad.id));
        }
        let mut node = Node { id, ..NO_NODE };
        for (j, dep) in deps.iter().enumerate() {
            if dep.id == 0 || !matches!(dep.kind, REQUIRED | OPTIONAL) {
                return Err(err(INVALID, id, dep.id));
            }
            if deps.iter().take(j).any(|d| d.id == dep.id) {
                return Err(err(DUPLICATE, id, dep.id));
            }
            if let Some(target) = services.iter().position(|s| s.id == dep.id) {
                node.needs |= bit(target);
            } else if dep.kind == REQUIRED {
                return Err(err(MISSING, id, dep.id));
            } else {
                node.gap = gap(node.gap, dep.id);
            }
        }
        *nodes.get_mut(i).ok_or(err(LIMIT, id, 0))? = node;
    }
    Ok((nodes, n))
}

fn cycle(nodes: &[Node], remaining: u16) -> Failure {
    let lowest = |mask| nodes.iter().enumerate().filter(|(i, _)| mask & bit(*i) != 0)
        .min_by_key(|(_, n)| n.id);
    let Some((mut i, mut node)) = lowest(remaining) else { return err(INVALID, 0, 0); };
    let mut path = bit(i);
    // Each residual node needs at least one other residual node. Follow
    // such edges until one repeats: the closing edge is on a real cycle.
    for _ in 0..ITEMS {
        let Some((next, child)) = lowest(node.needs & remaining) else {
            return err(INVALID, node.id, 0);
        };
        i = next;
        if path & bit(i) != 0 { return err(CYCLE, node.id, child.id); }
        path |= bit(i);
        node = child;
    }
    err(INVALID, 0, 0)
}

fn calculate(input: &Proposal) -> Result<Plan, Failure> {
    let (mut graph, n) = graph(input)?;
    let nodes = graph.get_mut(..n).ok_or(err(LIMIT, 0, 0))?;
    let mut plan = Plan::new(OK, 0, 0);
    let mut done = 0;
    for slot in plan.start.iter_mut().take(n) {
        let next = nodes.iter().enumerate()
            .filter(|(i, node)| done & bit(*i) == 0 && node.needs & !done == 0)
            .min_by_key(|(_, node)| node.id);
        let Some((i, node)) = next else { return Err(cycle(nodes, !done)); };
        let mut degraded = node.gap;
        for (d, dep) in nodes.iter().enumerate().filter(|(j, _)| node.needs & bit(*j) != 0) {
            // All prerequisites have been computed by this point.
            debug_assert!(done & bit(d) != 0);
            degraded = gap(degraded, dep.gap);
        }
        *slot = Step { id: node.id, optional_gap: degraded };
        nodes.get_mut(i).ok_or(err(INVALID, 0, 0))?.gap = degraded;
        done |= bit(i);
    }
    for (dest, step) in plan.stop.iter_mut().zip(plan.start.iter().take(n).rev()) {
        *dest = step.id;
    }
    plan.count = n as u32;
    Ok(plan)
}

#[no_mangle]
pub extern "C" fn os_service_plan_v1(proposal: Proposal) -> Plan {
    calculate(&proposal).unwrap_or_else(|why| Plan::new(why.status, why.service, why.dependency))
}
