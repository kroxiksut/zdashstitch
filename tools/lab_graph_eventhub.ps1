# Runs installed Zabbix JavaScript on the authorized z8 lab with a minimal DOM.
# No credentials, writes to the server, browser, or network update are needed.
$ErrorActionPreference = 'Stop'
$labHost = 'z8'
$hostname = & ssh -o BatchMode=yes -o ConnectTimeout=8 $labHost hostname
if ($LASTEXITCODE -ne 0 -or ($hostname | Select-Object -First 1).Trim() -ne 'z8') {
    throw 'The authorized z8 laboratory is unavailable.'
}
$version = & ssh -o BatchMode=yes $labHost 'zabbix_server --version | head -n 1'
if ($LASTEXITCODE -ne 0 -or $version -notmatch '\b8\.0\.0\b') {
    throw 'This test is limited to the independently checked Zabbix 8.0.0 lab.'
}
$base = & ssh -o BatchMode=yes $labHost 'cat /usr/share/zabbix/ui/js/class.event-hub.event.js /usr/share/zabbix/ui/js/class.event-hub.js /usr/share/zabbix/ui/js/class.widget-base.js'
if ($LASTEXITCODE -ne 0) { throw 'Could not read the installed event transport.' }
$graph = & ssh -o BatchMode=yes $labHost 'cat /usr/share/zabbix/ui/widgets/svggraph/assets/js/class.widget.js'
if ($LASTEXITCODE -ne 0) { throw 'Could not read the installed graph widget.' }
$prefix = @'
const assert = require('node:assert/strict');
global.document = {createElement: () => ({})};
const CWidgetsData = {DATA_TYPE_TIME_PERIOD:'_timeperiod', DATA_TYPE_ITEM_ID:'_itemid', DATA_TYPE_ITEM_IDS:'_itemids'};
'@
$middle = @'
const ZABBIX = {EventHub: new CEventHub()};
class CWidget extends CWidgetBase {
  _makeView() {} fire() { return true; } _startUpdating() {} onStart() {}
  getFieldsData() { return {time_period: this.period}; }
  promiseUpdate() { return Promise.resolve(); }
}
'@
$check = @'
(async () => {
  const opts = {type:'svggraph', name:'test', view_mode:0,
    defaults:{name:'Graph', out:[{type:'_itemid'}, {type:'_itemids'}, {type:'_timeperiod'}]},
    dashboard:{}, dashboard_page:{unique_id:'page'}, unique_id:'sender', fields:{reference:'ABCDE'}};
  const sender = new CWidgetSvgGraph(opts);
  const receiver = new CWidgetSvgGraph({...opts, unique_id:'receiver', fields:{reference:'FGHIJ',
    ds:[{itemids:[{_reference:'ABCDE._itemid'}]}], time_period:{_reference:'ABCDE._timeperiod'}}});
  sender.updateItemBroadcast(['101'], 0);
  receiver.start();
  const received = () => receiver.getFieldsReferredData();
  assert.deepEqual(received().get('ds/0/itemids/0').value, ['101']);
  sender.updateItemBroadcast(['202'], 0);
  assert.deepEqual(received().get('ds/0/itemids/0').value, ['202']);
  sender.period = {from:'now-2h', to:'now'};
  await sender.promiseUpdate();
  assert.deepEqual(received().get('time_period').value, sender.period);
  const other = new CWidgetSvgGraph({...opts, unique_id:'other', fields:{reference:'OTHER'}});
  other.updateItemBroadcast(['303'], 0);
  assert.deepEqual(received().get('ds/0/itemids/0').value, ['202']);
  assert.throws(() => sender.broadcast({_hostid:['1']}));
  receiver.destroy();
  sender.updateItemBroadcast(['404'], 0);
  assert.equal(received().size, 0);
  console.log('PASS: Zabbix 8.0.0 start() subscriptions, cached and changed items, period, isolation, channel rejection, and cleanup; DOM and updating stubbed.');
})().catch(error => { console.error('FAIL:', error.message); process.exitCode = 1; });
'@
($prefix + "`n" + ($base -join "`n") + "`n" + $middle + "`n" + ($graph -join "`n") + "`n" + $check) | node
if ($LASTEXITCODE -ne 0) { throw 'The laboratory event transport test failed.' }
