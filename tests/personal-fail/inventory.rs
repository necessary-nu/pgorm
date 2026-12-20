use pgorm::personal::Inventory;
use pgorm::tests_cfg::scoped::note;

fn main() {
    let _ = Inventory::<()>::new().entity::<note::Entity>();
}
