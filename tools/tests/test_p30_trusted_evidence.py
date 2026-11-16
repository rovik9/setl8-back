"""Read-only saved-capture validation. All altered records are disposable test data."""
import copy
import sys
from pathlib import Path
import unittest
sys.path.insert(0,str(Path(__file__).parents[1]))
import p30_acquire as p
import p30_trusted_evidence as t
import p30_store_import as importer

class ProvenanceTests(unittest.TestCase):
    def test_endpoint_method_request_response_hash_and_id_must_bind(self):
        directory=t.receipt.ORIGINAL;stem='01-solana_public_devnet-getGenesisHash';label='solana_public_devnet'
        req=(directory/(stem+'.request.json')).read_bytes();raw=(directory/(stem+'.response.bin')).read_bytes();meta=p.strict((directory/(stem+'.capture.json')).read_bytes())
        self.assertEqual(t.validate_record(label,'getGenesisHash',[],req,raw,meta),'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG')
        for field,value in [('endpoint','https://arbitrary.example/'),('operator','fixture_alpha'),('method','sendTransaction'),('params',['other_wallet']),('response_sha256','0'*64),('request_sha256','0'*64),('status',403),('truncated',True),('received_unix_ns',str(p.U64))]:
            bad=copy.deepcopy(meta);bad[field]=value
            with self.assertRaises(p.Unavailable,msg=field):t.validate_record(label,'getGenesisHash',[],req,raw,bad)
        changed=p.canonical({'jsonrpc':'2.0','id':999,'result':'x'});bad=copy.deepcopy(meta);bad['response_sha256']=p.sha(changed)
        with self.assertRaises(p.Unavailable):t.validate_record(label,'getGenesisHash',[],req,changed,bad)
        duplicate=b'{"jsonrpc":"2.0","id":1,"id":1,"result":"x"}';bad=copy.deepcopy(meta);bad['response_sha256']=p.sha(duplicate)
        with self.assertRaises(p.Unavailable):t.validate_record(label,'getGenesisHash',[],req,duplicate,bad)
    def test_current_capture_cannot_select_arbitrary_path(self):
        with self.assertRaises(p.Unavailable):t.checked_current(Path('/tmp/arbitrary'))
    def test_actual_saved_bindings_and_sdk_derivations_recompute(self):
        observation,source=t.historical()
        self.assertEqual(observation['evidence_purpose'],'chain_observation')
        self.assertEqual(observation['challenge_id'],'0')
        self.assertFalse(observation['metadata_cryptographic_proof'])
        self.assertGreater(len(source['blobs']),0)
    def test_actual_charge_never_guesses_ambiguous_bps_or_uses_floats(self):
        price=9_007_199_254_740_993;fee=(price*40+9999)//10000
        origin={'reported_pool_credit_atoms':str(price//2),'reported_platform_credit_atoms':str(price-price//2),'reported_fee_atoms':str(fee),'reported_token_debit_atoms':str(price+fee),'token_mint':'test','token_decimals':'6'}
        charge=importer.actual_charge(origin)
        self.assertEqual(charge['tier_price_atoms'],str(price));self.assertEqual(charge['purchase_fee_bps'],'40');self.assertEqual(charge['purchase_fee_atoms'],str(fee))
        ambiguous={**origin,'reported_pool_credit_atoms':'1','reported_platform_credit_atoms':'0','reported_fee_atoms':'1','reported_token_debit_atoms':'2'}
        self.assertIsNone(importer.actual_charge(ambiguous))

if __name__=='__main__':unittest.main()
