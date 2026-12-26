use super::*;
use std::fs;

mod exchange_tests;
mod summary_tests;
mod import_tests;
mod session_tests;
mod insights_tests;

fn divisions() -> [String; 4] {
    ["Север", "Восток", "Юг", "Запад"].map(String::from)
}

fn create() -> (tempfile::TempDir, Catalog) {
    let base = tempfile::tempdir().unwrap();
    let store = Catalog::create(&base.path().join("fresh.sqlite3"), divisions()).unwrap();
    (base, store)
}

fn source(name: &str) -> Edit {
    Edit::AddSource { name: name.into() }
}

fn edit(store: &mut Catalog, command: Edit) -> Snapshot {
    let stamp = store.snapshot().unwrap().stamp;
    store.edit(&stamp, command).unwrap()
}

#[test]
fn clean_file_is_explicit_never_mutates_incompatible_input() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("existing.sqlite3");
    assert!(Catalog::open(&path).is_err());
    assert!(!path.exists());
    for kind in ["nonsense", "legacy", "future", "fake"] {
        let file = temp.path().join(kind);
        if kind=="nonsense" {
            fs::write(&file, b"synthetic unknown format").unwrap();
        } else {
            let other = rusqlite::Connection::open(&file).unwrap();
            other.execute_batch("CREATE TABLE sample(n INTEGER); INSERT INTO sample VALUES(5);").unwrap();
            if kind!="legacy" {
                other.pragma_update(None,"application_id",APPLICATION_ID).unwrap();
                other.pragma_update(None,"user_version",if kind=="future" { FORMAT+1 } else { FORMAT }).unwrap();
            }
        }
        let bytes = fs::read(&file).unwrap();
        assert!(Catalog::open(&file).is_err());
        assert!(Catalog::create(&file, divisions()).is_err());
        assert_eq!(bytes,fs::read(&file).unwrap());
        assert!(!temp.path().join(format!("{kind}-wal")).exists());
    }
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(),4);
}

#[test]
fn all_sources_are_peers_with_permanent_identity() {
    let (home,mut db)=create();
    let initial=db.snapshot().unwrap();
    assert_eq!(initial.registry.divisions.len(),4);
    assert_eq!(initial.registry.sources.len(),0);
    let mut ids = Vec::new();
    for i in 1..=11 {
        let added=edit(&mut db,source(&format!("Пункт {i}")));
        let items=&added.registry.sources;
        assert_eq!(items.len(),i);
        assert!(items.iter().all(|s| !s.archived));
        let id=items.last().unwrap().id.clone();
        assert!(!ids.contains(&id)); ids.push(id);
        if [1,2,3,10,11].contains(&i) {
            drop(db);
            db=Catalog::open(&home.path().join("fresh.sqlite3")).unwrap();
            assert_eq!(db.snapshot().unwrap(),added);
        }
    }
    let original=db.snapshot().unwrap();
    for name in [" ", "ПУНКТ  1", "Пункт 1...", "Зал\n1"] {
        assert!(db.edit(&original.stamp,source(name)).is_err(),"{name}");
    }
    assert!(db.edit(&initial.stamp,source("Stale")).is_err());
    assert_eq!(db.snapshot().unwrap(),original);
    let moved=edit(&mut db,Edit::UpdateSource { id:ids[10].clone(),name:"Новый".into(),index:0,archived:true });
    assert_eq!(moved.registry.sources[0].id,ids[10]);
    assert!(moved.registry.sources[0].archived);
    let restored=edit(&mut db,Edit::UpdateSource { id:ids[10].clone(),name:"Другое".into(),index:1,archived:false });
    assert_eq!(restored.registry.sources[1].id,ids[10]);
    let first=initial.registry.divisions[0].id.clone();
    let second=initial.registry.divisions[1].id.clone();
    edit(&mut db, Edit::RenameDivision{id:first.clone(),name:"Бывший север".into()});
    let renamed=edit(&mut db,Edit::RenameDivision{id:second,name:"Север".into()});
    assert_eq!(renamed.registry.divisions[0].id, first);
    assert_ne!(renamed.registry.divisions[1].id, first);
    let (_,mut other)=create();
    assert!(other.edit(&initial.stamp,source("Foreign")).is_err());
}

fn output() -> Definition {
    let field = |name: &str, unit: &str| Field {
        name: name.into(), unit: unit.into(), required: true, nonnegative: true, digits: 2,
    };
    Definition {
        fields: vec![field("Объём", "шт"), field("Часы", "ч")],
        result: "Выработка".into(), unit: "шт/ч".into(), digits: 2,
        formula: Formula::Ratio { numerator: 0, denominator: 1, factor: 1.0 },
    }
}

fn add_view(spec: Definition) -> Edit {
    Edit::AddView { name: "Пример нагрузки".into(), description: "Проба".into(), definition: spec }
}

fn mapping(indexes: [u32; 4], definition: usize) -> Mapping {
    let columns = indexes.into_iter().zip(["Отдел", "Работа", "План", "Время"])
        .map(|(index,title)| Column { index, title: title.into() }).collect();
    Mapping {
        definition,
        layout: Layout { sheet:"xl/worksheets/sheet1.xml".into(), header:1, start:2, columns },
    }
}

fn add_profile(view: &str, name: &str, mapping: Mapping) -> Edit {
    Edit::AddProfile { view:view.into(), name:name.into(), mapping }
}

#[test]
fn published_versions_are_stable_and_checked_at_the_boundary() {
    let (_tmp, mut db) = create();
    let start = db.snapshot().unwrap();
    for invalid in [
        Formula::Sum { field: 7 },
        Formula::Sum { field: 1 },
        Formula::Ratio { numerator: 0, denominator: 0, factor: 1.0 },
        Formula::Ratio { numerator: 1, denominator: 2, factor: 1.0 },
        Formula::Ratio { numerator: 0, denominator: 1, factor: 0.0 },
        Formula::Ratio { numerator: 0, denominator: 1, factor: f64::NAN },
    ] {
        let mut bad = output();
        bad.formula = invalid;
        assert!(db.edit(&start.stamp, add_view(bad)).is_err());
    }
    let mut pct = output();
    pct.formula = Formula::Ratio { numerator:0, denominator:1, factor:100.0 };
    pct.unit="%".into();
    assert!(db.edit(&start.stamp,add_view(pct)).is_err());
    assert!(serde_json::from_str::<Formula>(r#"{"op":"sum","field":0,"eval":"script"}"#).is_err());
    let built_in = start.registry.views[0].id.clone();
    assert!(db.edit(&start.stamp, Edit::Define {view:built_in,definition:output()}).is_err());
    assert_eq!(db.snapshot().unwrap(),start);
    let first=edit(&mut db,add_view(output()));
    let view=first.registry.views[1].id.clone();
    for invalid in [mapping([1,1,2,3],1),mapping([1,2,3,4],2),mapping([0,2,3,4],1)] {
        assert!(db.edit(&first.stamp,add_profile(&view,"Шаблон",invalid)).is_err());
    }
    let a=mapping([1,2,3,4],1);
    let b=mapping([4,3,1,2],1);
    let p=edit(&mut db,add_profile(&view,"Шаблон",a.clone())).registry.profiles[0].id.clone();
    let remap=Edit::Remap{profile:p.clone(),mapping:b.clone()};
    let last=edit(&mut db,remap.clone());
    assert_eq!(edit(&mut db,remap),last);
    let mut new=output();
    new.formula=Formula::Ratio{numerator:0,denominator:1,factor:10.0};
    let done=edit(&mut db,Edit::Define{view:view.clone(),definition:new.clone()});
    let v=done.registry.view(&view).unwrap();
    assert_eq!(v.versions,[output(),new]);
    assert!(v.definition(0).is_err() && v.definition(3).is_err());
    let old=done.registry.profile(&p).unwrap();
    assert_eq!(old.versions,[a,b]);
    assert_eq!(old.mapping(1).unwrap().definition,1);
    assert!(old.mapping(0).is_err());
    assert!(db.edit(&done.stamp,add_profile(&view,"Устаревший",mapping([1,2,3,4],1))).is_err());
    let final_state=edit(&mut db,add_profile(&view,"Новый",mapping([1,2,3,4],2)));
    assert_ne!(final_state.registry.profiles[1].id,p);
    assert_eq!(final_state.stamp.revision,start.stamp.revision+5);
}


fn registered(db: &mut Catalog, count: usize) -> Binding {
    for n in 0..count { edit(db, source(&format!("Источник {}",n+1))); }
    let view=db.snapshot().unwrap().registry.views[0].id.clone();
    let s=edit(db,add_profile(&view,"Основной",mapping([1,2,3,4],1)));
    Binding {
        view,definition:1,profile:s.registry.profiles[0].id.clone(),version:1,
        source:s.registry.sources[0].id.clone(),period:day("2026-01-15"),
    }
}

fn day(value: &str) -> Period {
    Period { first:value.into(), last:value.into() }
}

const TITLE: &str = "Изделие / разрез\\проверка\nдва м+шт";

fn book(values: &[(Option<f64>,Option<f64>)]) -> Workbook {
    let rows=values.iter().enumerate().map(|(i,&(amount,quantity))| RawRow {
        line:(i+2) as u32,division:"Север".into(),work:TITLE.into(),values:vec![amount,quantity],
    }).collect::<Vec<_>>();
    Workbook {digest:digest(&serde_json::to_vec(&rows).unwrap()), rows}
}

#[test]
fn verify_references_periods_repeated_rows_and_exact_numeric_roundtrip() {
    let (_tmp,mut db)=create();
    let binding=registered(&mut db,1);
    let snapshot=db.snapshot().unwrap();
    let registry=&snapshot.registry;
    for (first,last) in [
        ("2026-01-15","2026-01-15"),("2026-01-29","2026-02-04"),("2024-02-01","2024-02-29")
    ] {
        Period{first:first.into(),last:last.into()}.validate().unwrap();
    }
    for (first,last) in [
        ("2026-2-3","2026-2-3"),("2025-02-29","2025-02-29"),("2026-02-01","2026-01-01"),
        ("2026-01-10","2026-01-11"),("0000-02-01","0000-02-01"),("2026-01-02","2026-02-01")
    ] {
        assert!(Period{first:first.into(),last:last.into()}.validate().is_err());
    }
    let mut data=book(&[(Some(2.3),None),(Some(2.3),None),(Some(1.2345678912345678),Some(0.0))]);
    let doc=Document::prepare(registry, binding.clone(),data.clone()).unwrap();
    let first=doc.fact_hash.clone();
    let saved=doc.bytes().unwrap();
    assert_eq!(Document::checked(&saved,registry).unwrap(),doc);
    assert_eq!(doc.rows[0].work,TITLE);
    assert_eq!(doc.rows[0].division,registry.divisions[0].id);
    assert_eq!(doc.rows.len(),3);
    data.rows.reverse();
    assert_eq!(Document::prepare(registry,binding.clone(),data.clone()).unwrap().fact_hash,first);
    data.rows.pop();
    assert_ne!(Document::prepare(registry,binding.clone(),data.clone()).unwrap().fact_hash,first);
    data.rows[0].division="Отсутствует".into();
    assert!(Document::prepare(registry,binding.clone(),data.clone()).is_err());
    let mut changed=doc.clone();
    changed.rows[1].values[0]=Some(2.34);
    assert!(Document::checked(&changed.bytes().unwrap(),registry).is_err());
    changed=doc.clone();
    changed.binding.version=70;
    assert!(Document::checked(&changed.bytes().unwrap(),registry).is_err());
    changed=doc.clone();
    changed.binding.source=registry.divisions[1].id.clone();
    assert!(Document::checked(&changed.bytes().unwrap(),registry).is_err());
    let newest=edit(&mut db,Edit::UpdateSource{id:binding.source.clone(),name:"Прошлое".into(),index:0,archived:true});
    assert_eq!(Document::checked(&saved,&newest.registry).unwrap(),doc);
    assert!(Document::prepare(&newest.registry,binding,book(&[(Some(1.0),None)])).is_err());
}


fn seed_document(db:&mut Catalog,binding:Binding,data:Workbook) -> String {
    use super::contributions::Entry;
    let state=db.snapshot().unwrap();
    let doc=Document::prepare(&state.registry,binding,data).unwrap();
    db.change(&state.stamp,|conn,now|{
        let id=registry::id(conn)?;
        Entry::put(conn,&id,&doc)?;
        now.next(conn,now.registry.clone())?;
        Ok(id)
    }).unwrap()
}

#[test]
fn actual_backup_validates_every_document_and_restores_to_a_new_epoch_only() {
    let (home,mut db)=create();
    let binding=registered(&mut db,3);
    let uid=seed_document(&mut db,binding.clone(),book(&[(Some(20.0),Some(2.0)),(None,Some(2.0))]));
    let before=db.snapshot().unwrap();
    let reserve=home.path().join("backup.sqlite3");
    let copy=home.path().join("restored.sqlite3");
    let receipt=db.backup(&reserve,&before.stamp).unwrap();
    assert_eq!((receipt.documents, receipt.rows),(1,2));
    assert!(db.backup(&reserve,&before.stamp).is_err());
    let saved=fs::read(&reserve).unwrap();
    assert_eq!(digest(&saved),receipt.sha256);
    let mut restored=Catalog::restore(&reserve,&receipt,&copy).unwrap();
    let after=restored.snapshot().unwrap();
    assert_eq!(before.registry,after.registry);
    assert_eq!(before.stamp.database,after.stamp.database);
    assert_ne!(before.stamp.epoch,after.stamp.epoch);
    assert_ne!(before.stamp.head,after.stamp.head);
    assert!(restored.edit(&before.stamp,source("Чужая эпоха")).is_err());
    let items=contributions::entries(&restored.db).unwrap();
    let doc=items[0].load(&restored.db,&after.registry).unwrap();
    assert_eq!(items[0].id,uid);
    assert_eq!(doc.binding,binding);
    assert_eq!(doc.rows[1].work,TITLE);
    assert_eq!(doc.rows[0].values,vec![Some(20.0),Some(2.0)]);
    edit(&mut restored,source("Отдельная копия"));
    assert!(Catalog::restore(&reserve,&receipt,&copy).is_err());
    assert_eq!(fs::read(&reserve).unwrap(),saved);
    let bad=home.path().join("corrupt.sqlite3");
    let invalid=home.path().join("refused.sqlite3");
    fs::write(&bad,&saved).unwrap();
    rusqlite::Connection::open(&bad).unwrap().execute("UPDATE contributions SET body=x'00'",[]).unwrap();
    assert!(Catalog::restore(&bad,&receipt,&invalid).is_err());
    let mut changed=receipt.clone();
    changed.sha256=digest(&fs::read(&bad).unwrap());
    assert!(Catalog::restore(&bad,&changed,&invalid).is_err());
    assert!(!invalid.exists());
    assert_eq!(db.snapshot().unwrap(),before);
    edit(&mut db,source("Более новая правка"));
    assert!(db.backup(&invalid,&before.stamp).is_err());
    assert!(!invalid.exists());
}

#[test]
fn no_partial_backup_or_silent_repair_on_corruption() {
    let (home,mut db)=create();
    let b=registered(&mut db,1);
    seed_document(&mut db,b,book(&[(Some(2.0),None)]));
    let original=db.snapshot().unwrap();
    let dest=home.path().join("rejected.sqlite3");
    db.db.execute("UPDATE contributions SET first_day='2026-01-01'",[]).unwrap();
    assert!(db.backup(&dest,&original.stamp).is_err());
    assert!(!dest.exists());
    db.db.execute_batch("CREATE TRIGGER do_nothing AFTER UPDATE ON state BEGIN SELECT 1; END;").unwrap();
    assert!(db.edit(&original.stamp,source("Подмена")).is_err());
    assert_eq!(db.snapshot().unwrap(),original);
    drop(db);
    let path=home.path().join("fresh.sqlite3");
    let original=fs::read(&path).unwrap();
    assert!(Catalog::open(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(),original);
    let link=home.path().join("linked");
    fs::hard_link(&path,&link).unwrap();
    assert!(database::regular_file(&link).is_err());
}


#[test]
fn stable_fragment_addresses_and_immutable_definitions() {
    use super::parts::{describe, reconstruct, Manifest, BLOCK_ROWS};
    let (_tmp,mut db)=create();
    let b=registered(&mut db,3);
    let snapshot=edit(&mut db,add_view(output()));
    let old=describe(&snapshot.registry).unwrap();
    assert_eq!(reconstruct(&old).unwrap(),snapshot.registry);
    let mut next=output();
    next.digits=3;
    let v=snapshot.registry.views[1].id.clone();
    let updated=edit(&mut db,Edit::Define{view:v,definition:next});
    let projection=describe(&updated.registry).unwrap();
    assert_eq!(projection.len(),old.len()+1);
    assert!(old.iter().all(|(k,val)|projection.get(k)==Some(val)));
    assert_eq!(reconstruct(&projection).unwrap(),updated.registry);
    let mut unknown=projection.clone();
    unknown.insert("unknown".into(),vec![1,2]);
    assert!(reconstruct(&unknown).is_err());
    let id="c".repeat(32);
    let mut data=book(&vec![(Some(3.0),Some(5.0));BLOCK_ROWS*2+1]);
    let doc=Document::prepare(&snapshot.registry,b.clone(),data.clone()).unwrap();
    let (manifest,parts)=Manifest::split(&id,&doc).unwrap();
    assert_eq!(parts.len(),3);
    assert_eq!(manifest.assemble(&id,&parts,&snapshot.registry).unwrap(),doc);
    assert!(manifest.assemble(&"a".repeat(32),&parts,&snapshot.registry).is_err());
    assert!(manifest.assemble(&id,&parts[..2],&snapshot.registry).is_err());
    let mut corrupt=parts.clone();
    corrupt.swap(0,1);
    assert!(manifest.assemble(&id,&corrupt,&snapshot.registry).is_err());
    data.rows[BLOCK_ROWS].values[0]=Some(7.0);
    data.rows.pop();
    let changed=Document::prepare(&snapshot.registry,b,data).unwrap();
    let (shorter,new_parts)=Manifest::split(&id,&changed).unwrap();
    assert_eq!(shorter.blocks[0],manifest.blocks[0]);
    assert_ne!(shorter.blocks[1],manifest.blocks[1]);
    assert_eq!(shorter.blocks.len(),2);
    assert!(shorter.assemble(&id,&parts,&snapshot.registry).is_err());
    assert_eq!(shorter.assemble(&id,&new_parts,&snapshot.registry).unwrap(),changed);
}


#[test]
fn ratio_factors_survive_storage_and_version_transport_bit_for_bit() {
    let mut spec = output();
    // Use both plain decimals and values with long round-trip forms.
    for factor in (1..=1024).map(|i| f64::from(i) / 137.0)
        .chain([1.0e-20, 1.0e20, 0.000000034567891234, 1.0000000000000002, f64::from_bits(1), f64::MAX]) {
        spec.formula = Formula::Ratio { numerator: 0, denominator: 1, factor };
        let encoded = serde_json::to_vec(&spec).unwrap();
        let recovered: Definition = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(spec, recovered, "coefficient changed during reload: {factor}");
        assert_eq!(encoded, serde_json::to_vec(&recovered).unwrap());
    }
}
