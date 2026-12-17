mod steps;
mod world;

use std::sync::{Arc, LazyLock};

use cucumber::ScenarioType;
use cucumber::World as _;
use cucumber::event::ScenarioFinished;
use cucumber::gherkin::{Feature, Rule, Scenario};
use futures_util::future::LocalBoxFuture;
use tokio::sync::RwLock;

use world::{Service, Turn};

const ALONE: &[&str] = &["Connections", "SDK", "Stalls"];

static TURNS: LazyLock<Arc<RwLock<()>>> = LazyLock::new(|| Arc::new(RwLock::new(())));

#[tokio::main]
async fn main() {
    Service::cucumber()
        .which_scenario(which)
        .before(before)
        .after(after)
        .fail_on_skipped()
        .run_and_exit(concat!(env!("CARGO_MANIFEST_DIR"), "/features"))
        .await;
}

fn runs_alone(feature: &Feature) -> bool {
    ALONE.contains(&feature.name.as_str())
}

fn which(feature: &Feature, _: Option<&Rule>, _: &Scenario) -> ScenarioType {
    if runs_alone(feature) {
        ScenarioType::Serial
    } else {
        ScenarioType::Concurrent
    }
}

fn before<'a>(
    feature: &'a Feature,
    _: Option<&'a Rule>,
    _: &'a Scenario,
    world: &'a mut Service,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let turns = TURNS.clone();
        world.turn = Some(if runs_alone(feature) {
            Turn::Alone {
                _guard: turns.write_owned().await,
            }
        } else {
            Turn::Shared {
                _guard: turns.read_owned().await,
            }
        });
    })
}

fn after<'a>(
    _: &'a Feature,
    _: Option<&'a Rule>,
    _: &'a Scenario,
    _: &'a ScenarioFinished,
    world: Option<&'a mut Service>,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        if let Some(world) = world {
            let _ = world.stop().await;
            world.turn = None;
        }
    })
}
