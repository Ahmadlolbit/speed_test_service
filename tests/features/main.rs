mod database;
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
const ALONE_TAG: &str = "serial";

static TURNS: LazyLock<Arc<RwLock<()>>> = LazyLock::new(|| Arc::new(RwLock::new(())));

#[tokio::main]
async fn main() {
    let with_database = database::admin_url().is_some();
    if !with_database {
        println!(
            "{} is not set: the scenarios tagged @{} are skipped",
            database::VARIABLE,
            database::TAG
        );
    }
    Service::cucumber()
        .which_scenario(which)
        .before(before)
        .after(after)
        .fail_on_skipped()
        .filter_run_and_exit(
            concat!(env!("CARGO_MANIFEST_DIR"), "/features"),
            move |feature, _, scenario| {
                with_database
                    || !feature
                        .tags
                        .iter()
                        .chain(&scenario.tags)
                        .any(|tag| tag == database::TAG)
            },
        )
        .await;
}

fn runs_alone(feature: &Feature, rule: Option<&Rule>, scenario: &Scenario) -> bool {
    ALONE.contains(&feature.name.as_str())
        || feature
            .tags
            .iter()
            .chain(rule.into_iter().flat_map(|rule| &rule.tags))
            .chain(&scenario.tags)
            .any(|tag| tag == ALONE_TAG)
}

fn which(feature: &Feature, rule: Option<&Rule>, scenario: &Scenario) -> ScenarioType {
    if runs_alone(feature, rule, scenario) {
        ScenarioType::Serial
    } else {
        ScenarioType::Concurrent
    }
}

fn before<'a>(
    feature: &'a Feature,
    rule: Option<&'a Rule>,
    scenario: &'a Scenario,
    world: &'a mut Service,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let turns = TURNS.clone();
        world.turn = Some(if runs_alone(feature, rule, scenario) {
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
            if let Some(url) = world.settings.get("DATABASE_URL") {
                database::remove(url).await;
            }
            world.turn = None;
        }
    })
}
