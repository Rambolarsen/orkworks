use super::{
    parent_startup_transport::{
        InitializeStep, OwnedParentStartupTransport, Scope, StartupStep, INITIALIZE_TIMEOUT,
        STARTUP_TIMEOUT,
    },
    NativeError, OwnedProcess,
};
use crate::taskmaster::codex_parent_startup_test_fixture;
use std::process::{Command, Stdio};

// This is a closed scripted local peer, not Codex or a provider.
const PEER: &str = r#"
import hashlib,json,sys
mode=sys.argv[1]
if mode=='init' or mode.startswith('init-'):
    initialize=json.loads(sys.stdin.readline())
    assert initialize['id']==1 and initialize['method']=='initialize'
    assert initialize['params']['clientInfo']['name']=='codex_app_server_daemon'
    excluded=['remoteControl/status/changed']
    if mode=='init-turn':
        excluded.append('account/rateLimits/updated')
        mode='init'
    assert initialize['params']['capabilities']=={
        'experimentalApi':False,
        'optOutNotificationMethods':excluded
    }
    if mode=='init-delayed':
        import time
        time.sleep(2.25)
        mode='init'
    response={'id':1,'result':{'platformOs':'macos','platformFamily':'unix','codexHome':'/fixture/home','userAgent':'fixture/0.173.0'}}
    if mode=='init-id':response['id']=2
    if mode=='init-home':response['result']['codexHome']='/other/home'
    if mode=='init-os':response['result']['platformOs']='linux'
    if mode=='init-family':response['result']['platformFamily']='windows'
    if mode=='init-version':response['result']['userAgent']='fixture/0.174.0'
    sys.stdout.write(json.dumps(response)+'\n');sys.stdout.flush()
    if mode=='init-start-status':
        # Simulate a server that ignores the opt-out, before the valid reply.
        status={'installationId':'SECRET_INSTALLATION','serverName':'SECRET_SERVER','status':'disabled','environmentId':None}
        sys.stdout.write(json.dumps({'method':'remoteControl/status/changed','params':status,'emittedAtMs':1234})+'\n')
        sys.stdout.flush()
    if mode!='init' and not mode.startswith('init-start-'):sys.stdin.read();sys.exit(0)
    assert json.loads(sys.stdin.readline())=={'method':'initialized'}
request=json.loads(sys.stdin.readline())
assert set(request)=={'id','method','params'} and request['id']==7 and request['method']=='thread/start'
p=request['params']
assert set(p)=={'approvalPolicy','sandbox','model','cwd','developerInstructions'}
assert p['approvalPolicy']=='never' and p['sandbox']=='read-only' and p['model']=='fixture-model' and p['cwd']=='/fixture/main'
assert hashlib.sha256(p['developerInstructions'].encode()).hexdigest()=='10e7e36996018b1e1aae8a5d1209aa8b0642f19d74e95019165c000f343cba5d'
thread={'id':'native-thread','sessionId':'native-session','cliVersion':'0.173.0','cwd':'/fixture/main','parentThreadId':None,'forkedFromId':None,'turns':[],'preview':''}
result={'approvalPolicy':'never','sandbox':{'type':'readOnly','networkAccess':False},'model':'fixture-model','cwd':'/fixture/main','thread':thread}
if mode=='init' or mode.startswith('init-start-'):
    result['modelProvider']=thread['modelProvider']='ork610-local'
    mode=mode.removeprefix('init-start-')
if mode=='provider': thread['modelProvider']='SECRET_PROVIDER_CANARY'
reply={'id':7,'result':result}
if mode=='wrong-id': reply['id']=8
if mode=='callback': reply={'id':7,'method':'server/request','params':{}}
if mode=='array': reply=['SECRET_ARRAY',{}]
if mode=='config-warning':
    sys.stdout.write(json.dumps({'method':'configWarning','params':{'summary':'SECRET_CONFIG'},'emittedAtMs':1234})+'\n')
if mode=='notification':
    # The valid reply below must not rescue an unexpected first frame.
    sys.stdout.write(json.dumps({'method':'SECRET_NOTIFICATION','params':{}})+'\n')
if mode=='error': reply={'id':7,'error':{'code':-1,'message':'SECRET_WIRE_CANARY'}}
if mode=='extra-envelope': reply['unexpected']=True
if mode=='preview': thread['preview']='not retained'
if mode=='turns': thread['turns']=[{}]
if mode=='missing': del thread['parentThreadId']
if mode=='network': result['sandbox']['networkAccess']=True
if mode=='timeout': sys.stdin.read();sys.exit(0)
if mode=='overlong': sys.stdout.write('x'*(1048577)+'\n')
elif mode=='duplicate': sys.stdout.write(json.dumps(reply).replace('"id": 7','"id": 8, "id": 7',1)+'\n')
elif mode=='malformed': sys.stdout.write('{bad\n')
else: sys.stdout.write(json.dumps(reply)+'\n')
sys.stdout.flush()
sys.stdin.read()
"#;

pub(super) fn peer(mode: &str) -> OwnedProcess {
    let mut command = Command::new("python3");
    command
        .args(["-I", "-B", "-c", PEER, mode])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    OwnedProcess::spawn(command).unwrap()
}

#[tokio::test]
async fn parent_startup_owned_pipe_matches_one_reply() {
    let mut owner = peer("ok");
    let transport = OwnedParentStartupTransport::take(&mut owner).unwrap();
    let result = transport
        .exchange(codex_parent_startup_test_fixture(7))
        .await
        .unwrap();
    assert_eq!(result.thread_id(), "native-thread");
    assert_eq!(result.session_id(), "native-session");
    assert_eq!(result.request_id(), 7);
    assert_eq!(
        result.classification(),
        "unverified-parent-startup-match-only"
    );
    assert!(OwnedParentStartupTransport::take(&mut owner).is_err());
    owner.shutdown().await;
}

#[tokio::test]
async fn parent_startup_owned_pipe_rejects_ambiguous_or_wider_reply() {
    for mode in [
        "wrong-id",
        "callback",
        "error",
        "extra-envelope",
        "preview",
        "turns",
        "missing",
        "network",
        "duplicate",
        "malformed",
    ] {
        let mut owner = peer(mode);
        let result = OwnedParentStartupTransport::take(&mut owner)
            .unwrap()
            .exchange(codex_parent_startup_test_fixture(7))
            .await;
        assert!(result.is_err(), "{mode}");
        owner.shutdown().await;
    }
}

#[tokio::test]
async fn parent_startup_owned_pipe_bounds_timeout_and_frame() {
    for (mode, expected) in [
        ("timeout", NativeError::Timeout),
        ("overlong", NativeError::Limit),
    ] {
        let mut owner = peer(mode);
        let result = OwnedParentStartupTransport::take(&mut owner)
            .unwrap()
            .exchange(codex_parent_startup_test_fixture(7))
            .await;
        assert!(matches!(result, Err(error) if error == expected), "{mode}");
        owner.shutdown().await;
    }
}

#[tokio::test]
async fn parent_startup_owned_pipe_initialization_is_fixed_and_uses_same_pipes() {
    assert_eq!(INITIALIZE_TIMEOUT, std::time::Duration::from_secs(10));
    assert_eq!(STARTUP_TIMEOUT, std::time::Duration::from_secs(2));
    let mut owner = peer("init-delayed");
    let mut transport = OwnedParentStartupTransport::take(&mut owner).unwrap();
    transport
        .initialize_for_qualification("/fixture/home", Scope::Startup)
        .await
        .unwrap();
    assert_eq!(transport.initialize_step(), InitializeStep::InitializedSent);
    let result = transport
        .exchange_for_qualification(
            codex_parent_startup_test_fixture(7),
            &mut StartupStep::Started,
        )
        .await
        .unwrap();
    assert_eq!(
        result.classification(),
        "unverified-parent-startup-match-only"
    );
    owner.shutdown().await;
}

#[tokio::test]
async fn parent_startup_owned_pipe_rejects_invalid_or_repeated_initialization() {
    for mode in [
        "init-id",
        "init-home",
        "init-os",
        "init-family",
        "init-version",
    ] {
        let mut owner = peer(mode);
        let mut transport = OwnedParentStartupTransport::take(&mut owner).unwrap();
        assert_eq!(
            transport
                .initialize_for_qualification("/fixture/home", Scope::Startup)
                .await,
            Err(NativeError::Shape),
            "{mode}"
        );
        assert_eq!(
            transport
                .initialize_for_qualification("/fixture/home", Scope::Startup)
                .await,
            Err(NativeError::Shape),
            "{mode} repeated"
        );
        assert!(transport
            .exchange_for_qualification(
                codex_parent_startup_test_fixture(7),
                &mut StartupStep::Started
            )
            .await
            .is_err());
        owner.shutdown().await;
    }
    let mut owner = peer("init");
    let mut transport = OwnedParentStartupTransport::take(&mut owner).unwrap();
    transport
        .initialize_for_qualification("/fixture/home", Scope::Startup)
        .await
        .unwrap();
    assert_eq!(
        transport
            .initialize_for_qualification("/fixture/home", Scope::Startup)
            .await,
        Err(NativeError::Shape)
    );
    transport
        .exchange_for_qualification(
            codex_parent_startup_test_fixture(7),
            &mut StartupStep::Started,
        )
        .await
        .unwrap();
    owner.shutdown().await;
}

#[tokio::test]
async fn synthetic_turn_excludes_only_remote_status_and_account_rate_limits() {
    let mut owner = peer("init-turn");
    let mut transport = OwnedParentStartupTransport::take(&mut owner).unwrap();
    transport
        .initialize_for_qualification("/fixture/home", Scope::Turn)
        .await
        .unwrap();
    owner.shutdown().await;
}
