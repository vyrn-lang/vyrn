// Etc::CacheSimulation, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/lrucache.vyrn. N is the first argument.

use std::collections::HashMap;

struct Random {
    last: i64,
}

impl Random {
    fn below(&mut self, max: i64) -> i64 {
        self.last = (self.last * 3877 + 29573) % 139968;
        self.last * max / 139968
    }
}

struct Node {
    key: String,
    value: String,
    prev: Option<usize>,
    next: Option<usize>,
}

struct Cache {
    capacity: usize,
    slots: HashMap<String, usize>,
    nodes: Vec<Node>,
    head: Option<usize>,
    tail: Option<usize>,
}

impl Cache {
    fn sized(capacity: usize) -> Cache {
        Cache { capacity, slots: HashMap::new(), nodes: Vec::new(), head: None, tail: None }
    }

    fn unlink(&mut self, i: usize) {
        let (prev, next) = (self.nodes[i].prev, self.nodes[i].next);
        match prev {
            Some(p) => self.nodes[p].next = next,
            None => self.head = next,
        }
        match next {
            Some(n) => self.nodes[n].prev = prev,
            None => self.tail = prev,
        }
    }

    fn link_first(&mut self, i: usize) {
        self.nodes[i].prev = None;
        self.nodes[i].next = self.head;
        match self.head {
            Some(h) => self.nodes[h].prev = Some(i),
            None => self.tail = Some(i),
        }
        self.head = Some(i);
    }

    fn holds(&mut self, key: &str) -> bool {
        let Some(&i) = self.slots.get(key) else {
            return false;
        };
        self.unlink(i);
        self.link_first(i);
        true
    }

    fn put(&mut self, key: &str, value: String) {
        if let Some(&i) = self.slots.get(key) {
            self.nodes[i].value = value;
            self.unlink(i);
            self.link_first(i);
            return;
        }
        let node = Node { key: key.to_string(), value, prev: None, next: None };
        let i = if self.nodes.len() < self.capacity {
            self.nodes.push(node);
            self.nodes.len() - 1
        } else {
            let i = self.tail.expect("a full cache has a tail");
            self.unlink(i);
            self.slots.remove(&self.nodes[i].key);
            self.nodes[i] = node;
            i
        };
        self.slots.insert(key.to_string(), i);
        self.link_first(i);
    }
}

fn main() {
    let order: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("N");
    let mut random = Random { last: 42 };
    let mut cache = Cache::sized(2500);
    let (mut hits, mut misses) = (0, 0);
    for r in 0..order {
        for _ in 0..1000 {
            let key = format!("item_{}", random.below(5000));
            if cache.holds(&key) {
                hits += 1;
                cache.put(&key, format!("updated_{r}"));
            } else {
                misses += 1;
                cache.put(&key, format!("new_{r}"));
            }
        }
    }
    println!("hits {hits} misses {misses} size {}", cache.slots.len());
}
