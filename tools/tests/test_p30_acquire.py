"""Disposable transport fixtures; never contacts an RPC or source/prototype database."""
import base64
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location('p30_acquire', Path(__file__).parents[1]/'p30_acquire.py')
p = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(p)
LABEL = next(iter(p.OPERATORS))


class Clock:
    def __init__(self):
        self.value = 1793470000000000000

    def now(self):
        return self.value

    def sleep(self, seconds):
        self.value += round(seconds*1_000_000_000)


class AcquisitionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.base = Path(self.temp.name)
        self.control = self.base/'control'; self.control.mkdir()
        self.job = self.base/'job'; self.job.mkdir()
        self.clock = Clock()
        self.called = 0

    def tearDown(self):
        self.temp.cleanup()

    def transport(self, status=200, raw=None, retry=None, truncated=False):
        def send(label, request, path, cap):
            self.called += 1
            body = raw if raw is not None else p.canonical({'jsonrpc':'2.0','id':json.loads(request)['id'],'result':'fixture-genesis'})
            p.immutable(path, body)
            return {'status':status,'headers':{'content-type':'application/json',**({'retry-after':retry} if retry is not None else {})},'transport_error':None,'truncated':truncated}
        return send

    def client(self, send=None, job=None):
        return p.Client(self.control,job or self.job,send or self.transport(),self.clock.now,self.clock.sleep)

    def test_strict_json_duplicate_numbers_and_id(self):
        for raw in [b'{"id":1,"id":1}',b'{"x":NaN}',b'{"x":1.5}']:
            with self.assertRaises(p.Unavailable):p.strict(raw)
        c=self.client(self.transport(raw=b'{"jsonrpc":"2.0","id":true,"result":"x"}'))
        with self.assertRaises(p.Unavailable):c.call(LABEL,'getGenesisHash',[])
        self.assertIn('blocked_reason',p.strict(c.state_path.read_bytes()))

    def test_method_endpoint_and_parameter_limits_before_network(self):
        c=self.client()
        for label,method,params in [(LABEL,'sendTransaction',['bytes']),(LABEL,'getTransaction',['other',{}]),('unknown','getGenesisHash',[]),(LABEL,'getMultipleAccounts',[['a'*32]*21,{'commitment':'finalized','encoding':'base64'}])]:
            with self.assertRaises(p.Unavailable):c.call(label,method,params)
        self.assertEqual(self.called,0)

    def test_raw_hashes_captures_and_spacing(self):
        c=self.client()
        for _ in range(2):
            value,capture=c.call(LABEL,'getGenesisHash',[])
            self.assertEqual(value,'fixture-genesis')
            self.assertEqual(capture['operator'],LABEL)
            self.assertEqual(len(capture['response_sha256']),64)
        self.assertGreaterEqual(int(capture['started_unix_ns']),1793470001000000000)
        self.assertEqual(len(list(self.job.glob('*.capture.json'))),2)
        self.assertEqual(len(list(self.job.glob('*.response.bin'))),2)
        for path in self.job.iterdir():
            self.assertEqual(path.stat().st_mode & 0o222,0)

    def test_retry_after_survives_restart_without_retry_or_rotation(self):
        c=self.client(self.transport(status=429,retry='3600'))
        with self.assertRaises(p.Unavailable):c.call(LABEL,'getGenesisHash',[])
        self.assertEqual(self.called,1)
        newjob=self.base/'newjob';newjob.mkdir()
        restarted=self.client(job=newjob)
        with self.assertRaises(p.Unavailable):restarted.call(LABEL,'getGenesisHash',[])
        self.assertEqual(self.called,1)
        self.assertGreater(int(restarted.state['operators'][LABEL]['not_before_ns']),self.clock.now()+3599*1_000_000_000)

    def test_retry_after_date_and_missing_header(self):
        self.assertEqual(p.retry_after('Sun, 01 Nov 2026 12:00:00 GMT',0),1793534400000000000)
        c=self.client(self.transport(status=429))
        with self.assertRaises(p.Unavailable):c.call(LABEL,'getGenesisHash',[])
        self.assertIn('blocked_reason',c.state)
        for value in ['bad','1.5','9'*100]:
            with self.assertRaises(p.Unavailable):p.retry_after(value,0)

    def test_denial_and_redirect_block_all_operators_and_restarts(self):
        for status in [403,302]:
            with self.subTest(status=status):
                if (self.control/'state.json').exists():(self.control/'state.json').unlink()
                job=self.base/str(status);job.mkdir()
                c=self.client(self.transport(status=status),job)
                with self.assertRaises(p.Unavailable):c.call(LABEL,'getGenesisHash',[])
                second=self.client(job=job)
                with self.assertRaises(p.Unavailable):second.call(list(p.OPERATORS)[1],'getGenesisHash',[])
                self.assertEqual(second.calls,0)

    def test_truncated_response_rpc_error_and_job_budget(self):
        c=self.client(self.transport(truncated=True))
        with self.assertRaises(p.Unavailable):c.call(LABEL,'getGenesisHash',[])
        self.assertEqual(len(list(self.job.glob('*.response.bin'))),1)
        self.assertGreater(int(c.state['operators'][LABEL]['not_before_ns']),self.clock.now())
        c.calls=p.MAX_CALLS
        with self.assertRaises(p.Unavailable):c.call(LABEL,'getGenesisHash',[])
        c.calls=0;c.raw_bytes=p.RAW_BUDGET
        with self.assertRaises(p.Unavailable):c.call(LABEL,'getGenesisHash',[])

    def test_interrupted_inflight_requires_review(self):
        p.atomic(self.control/'state.json',{'schema':1,'operators':{LABEL:{'inflight':True}}})
        c=self.client()
        with self.assertRaises(p.Unavailable):c.call(LABEL,'getGenesisHash',[])
        self.assertEqual(self.called,0)
        self.assertIn('interrupted',c.state['blocked_reason'])

    def test_null_is_absence_not_wrong_shape_and_exact_account_bytes(self):
        self.assertIsNone(p.account('wallet_profile','a'*32,None)['owner'])
        data=base64.b64encode(b'\0\1').decode()
        a={'owner':'a'*32,'data':[data,'base64'],'lamports':9007199254740993,'rentEpoch':p.U64,'executable':False,'space':2}
        self.assertEqual(p.account('mint','b'*32,a)['data_base64'],data)
        for bad in [{},dict(a,space=3),dict(a,data=[data,'jsonParsed']),dict(a,executable=0)]:
            with self.assertRaises(p.Unavailable):p.account('mint','b'*32,bad)
        for invalid in [True,-1,p.U64+1,'100']:
            with self.assertRaises(p.Unavailable):p.uint(invalid)

    def test_context_slots_and_batch_counts_are_not_reinterpreted(self):
        slot,items=p.contextual({'context':{'slot':9007199254740993,'apiVersion':'x'},'value':[None]},1)
        self.assertEqual(slot,9007199254740993)
        self.assertEqual(items,[None])
        for bad in [{'context':{'slot':'123'},'value':[None]},{'context':{'slot':123},'value':[]},{'value':[None]}]:
            with self.assertRaises((p.Unavailable,KeyError)):p.contextual(bad,1)

    def test_transaction_optional_display_decimals_are_exact_and_never_atom_inputs(self):
        raw=b'{"jsonrpc":"2.0","id":1,"result":{"meta":{"postTokenBalances":[{"uiTokenAmount":{"uiAmount":9007199254740993.123456,"amount":"9007199254740993123456"}}]}}}'
        v=p.transaction_json(raw)
        amount=v['result']['meta']['postTokenBalances'][0]['uiTokenAmount']['uiAmount']
        self.assertEqual(str(amount),'9007199254740993.123456')
        with self.assertRaises(p.Unavailable):p.uint(amount)
        client=self.client(self.transport(raw=raw))
        result,_=client.call(LABEL,'getTransaction',[p.SIGNATURE,{'encoding':'json','commitment':'finalized','maxSupportedTransactionVersion':0}],p.TX_CAP)
        self.assertEqual(str(result['meta']['postTokenBalances'][0]['uiTokenAmount']['uiAmount']),'9007199254740993.123456')
        for raw in [b'{"result":{"slot":1.5}}',b'{"id":1,"id":1}',b'{"result":{"meta":{"preTokenBalances":[{"uiTokenAmount":{"uiAmount":NaN}}]}}}']:
            with self.assertRaises(p.Unavailable):p.transaction_json(raw)

    def test_receipt_availability_shapes_do_not_imply_authentication(self):
        self.assertFalse(p.status_presence({'context':{'slot':1},'value':[None]}))
        self.assertFalse(p.transaction_presence(None))
        self.assertEqual(p.address_history_count([]),'0')
        for bad in ['present',{}, {'slot':1,'transaction':{'signatures':['wrong'],'message':{}},'meta':{},'blockTime':None}]:
            with self.assertRaises(p.Unavailable):p.transaction_presence(bad)

    def test_rpc_error_is_saved_and_stops_without_empty_success(self):
        raw=b'{"jsonrpc":"2.0","id":1,"error":{"code":-32005,"message":"fixture unavailable"}}'
        client=self.client(self.transport(raw=raw))
        with self.assertRaisesRegex(p.Unavailable,'rpc_error'):client.call(LABEL,'getGenesisHash',[])
        self.assertEqual(self.called,1)
        self.assertEqual(next(self.job.glob('*.response.bin')).read_bytes(),raw)
        self.assertGreater(int(client.state['operators'][LABEL]['not_before_ns']),self.clock.now())


if __name__=='__main__':unittest.main()
