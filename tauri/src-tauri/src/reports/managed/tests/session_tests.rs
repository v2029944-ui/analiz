use super::*;
use super::exchange_tests::xlsx;
use crate::storage::managed::session::{ManagedReply as Reply, ManagedRequest as Request, Session};

fn state(reply:Reply) -> (Snapshot,String) {
    let Reply::Catalog {state:Some(snapshot),scope:Some(scope),..}=reply else {panic!("catalog expected")};
    (snapshot,scope)
}

fn change(session:&mut Session,s:&Snapshot,edit:Edit)->Snapshot {
    state(session.call("actor",Request::Edit{stamp:s.stamp.clone(),edit},None).unwrap()).0
}

#[test]
fn session_has_no_implicit_creation_no_renderer_paths_and_no_cross_workspace_confirmation() {
    let profile=tempfile::tempdir().unwrap();
    let samples=tempfile::tempdir().unwrap();
    let base=profile.path().join("managed");
    let mut session=Session::new(base.clone());
    assert!(matches!(session.call("actor",Request::Catalog{},None).unwrap(),
        Reply::Catalog{state:None,scope:None,..}));
    assert!(!base.exists());
    assert!(serde_json::from_str::<Request>(r#"{"kind":"catalog","path":"other"}"#).is_err());
    assert!(serde_json::from_str::<Request>(r#"{"kind":"apply","review":"fake","replace":true}"#).is_err());
    let create=||Request::Create{divisions:divisions()};
    let (current,scope)=state(session.call("actor",create(),None).unwrap());
    assert!(session.call("actor",create(),None).is_err());
    let current=change(&mut session,&current,source("Один"));
    let view=current.registry.views[0].id.clone();
    let stamp=current.stamp.clone();
    let folder=samples.path();
    drop(xlsx(&folder.join("one.xlsx"),100,4,false,0));
    drop(xlsx(&folder.join("two.xlsx"),20,2,true,0));
    fs::write(folder.join("~$skip.xlsx"),b"ignore").unwrap();
    fs::write(folder.join("ignore.txt"),b"ignore").unwrap();
    let choose=|stamp:Stamp|Request::Choose{stamp,folder:true};
    let list=session.call("actor",choose(stamp.clone()),Some(folder.to_path_buf())).unwrap();
    let Reply::Files{selection,files}=list else {panic!("files expected")};
    assert_eq!(files,["one.xlsx","two.xlsx"]);
    let inspect=|index|Request::Inspect{
        stamp:stamp.clone(),selection:selection.clone(),index,sheet:None,header:1,
    };
    assert!(session.call("actor",inspect(2),None).is_err());
    let result=session.call("actor",inspect(1),None).unwrap();
    let Reply::Sample{sample}=result else {panic!("header sample expected")};
    assert_eq!(sample.columns[0].title,"Время");
    assert_eq!(sample.columns[3].title,"Отдел");
    assert_eq!(sample.sheets[0].name,"Лист");
    let current=change(&mut session,&current,add_profile(&view,"План",mapping([1,2,3,4],1)));
    assert!(session.call("actor",inspect(0),None).is_err());
    let stamp=current.stamp.clone();
    let rep=session.call("actor",choose(stamp.clone()),Some(folder.to_path_buf())).unwrap();
    let Reply::Files{selection,..}=rep else {panic!("files expected")};
    let binding=Binding{view,definition:1,profile:current.registry.profiles[0].id.clone(),
        version:1,source:current.registry.sources[0].id.clone(),period:day("2026-01-15")};
    let preview=||Request::Preview{stamp:stamp.clone(),selection:selection.clone(),index:0,binding:binding.clone()};
    let result=session.call("actor",preview(),None).unwrap();
    let Reply::Review{review,preview:proof}=result else {panic!("review expected")};
    assert_eq!(proof.sample[0].work,TITLE);
    let apply=||Request::Apply{stamp:stamp.clone(),review:review.clone(),approvals:Approvals{replace:true,together:true}};
    assert!(session.call("other",apply(),None).is_err());
    assert!(session.call("actor",apply(),None).is_err());
    drop(session);
    let mut fresh=Session::new(base);
    let (again,restored)=state(fresh.call("actor",Request::Catalog{},None).unwrap());
    assert_eq!((current,scope),(again,restored));
    assert!(fresh.call("actor",preview(),None).is_err());
    assert!(fresh.call("actor",apply(),None).is_err());
}

#[test]
fn selected_analytics_read_and_csv_consent_are_typed_and_path_free() {
    let home = tempfile::tempdir().unwrap();
    let mut session = Session::new(home.path().join("managed"));
    let (current, _) = state(session.call("actor", Request::Create { divisions: divisions() }, None).unwrap());
    let req = serde_json::json!({
        "kind": "analyze", "stamp": current.stamp,
        "query": { "view": current.registry.views[0].id, "definition": 1,
                   "window": {"kind": "last_day"}, "sources": {"kind": "all"} },
        "options": {"trend": true, "comparison": {"kind": "previous"}, "detail": {"offset": 0,"limit": 50}}
    });
    let call: Request = serde_json::from_value(req.clone()).expect("typed analytics request");
    let response = serde_json::to_value(session.call("actor", call, None).unwrap()).unwrap();
    assert_eq!(response["kind"], "analysis");
    assert_eq!(response["data"]["summary"]["stamp"]["head"], current.stamp.head);
    assert!(response["data"]["summary"]["period"].is_null());
    assert!(response["data"]["baseline"].is_null());
    assert_eq!(response["data"]["trend"], serde_json::json!([]));
    assert_eq!(response["data"]["detail"], serde_json::json!([]));

    let mut bad = req;
    bad["options"]["detail"]["limit"] = 0.into();
    assert!(session.call("actor", serde_json::from_value(bad.clone()).unwrap(), None).is_err());
    bad["options"]["comparison"]["unknown"] = true.into();
    assert!(serde_json::from_value::<Request>(bad).is_err());
    let mut save = serde_json::json!({
        "kind":"choose_csv", "stamp": current.stamp,
        "sheet":{"meta":[["Вид","Сводка"]],"blocks":[{"kind":"chart","title":"График","headers":["Отдел","Сумма"],
            "caption":"","rows":[["Север","0,00"]],"footer":["Итого","0,00"]}]}
    });
    let cancel: Request = serde_json::from_value(save.clone()).expect("native dialog contract");
    assert!(matches!(session.call("actor", cancel, None).unwrap(), Reply::Cancelled {}));
    save["path"] = "foreign.csv".into();
    assert!(serde_json::from_value::<Request>(save).is_err());
}
