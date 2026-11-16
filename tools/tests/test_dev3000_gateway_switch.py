import copy
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import dev3000_gateway_switch as switcher


class GatewaySwitch(unittest.TestCase):
    def test_borrowed_owner_stops_before_mutation(self):
        state = {'build': {'sha256': 'old'}}
        with patch.object(switcher.profile, 'marker'), patch.object(switcher.profile, 'load', return_value=state), \
             patch.object(switcher.profile, 'checked', return_value={'owner': 'other'}), \
             patch.object(switcher, 'stop_gateway') as stop:
            with self.assertRaisesRegex(RuntimeError, 'borrowed'):
                switcher.switch('activate', 'operator')
            stop.assert_not_called()

    def test_exact_rollback_retains_database_and_uses_prior_artifact(self):
        with tempfile.TemporaryDirectory() as directory:
            rollback = Path(directory) / 'rollback.json'
            pg = {'pid': 9}
            db = {'schema': 14, 'lineage': 'saved'}
            old = {'sha256': 'old'}
            new = {'sha256': 'new'}
            state = {'phase': 'running', 'build': copy.deepcopy(old),
                     'gateway': {'owner': 'operator', 'sha256': 'old'}}

            def checked(resource, state):
                return pg if resource == 'postgres' else state.get('gateway')

            def stop(state, owner):
                self.assertEqual(owner, 'operator')
                state['gateway'] = None

            def start(state, recipe, owner):
                state['build'] = recipe
                state['gateway'] = {'owner': owner, 'sha256': recipe['sha256']}

            with patch.object(switcher, 'ROLLBACK', rollback), patch.object(switcher.profile, 'marker'), \
                 patch.object(switcher.profile, 'load', return_value=state), \
                 patch.object(switcher.profile, 'checked', side_effect=checked), \
                 patch.object(switcher, 'database', return_value=db), \
                 patch.object(switcher, 'checked_recipe', return_value=new), \
                 patch.object(switcher, 'checked_artifact'), \
                 patch.object(switcher, 'stop_gateway', side_effect=stop), \
                 patch.object(switcher, 'start_gateway', side_effect=start):
                self.assertEqual(switcher.switch('activate', 'operator')['gateway']['sha256'], 'new')
                self.assertEqual(json.loads(rollback.read_bytes())['prior_build'], old)
                with patch.object(switcher, 'database', return_value={**db, 'lineage': 'changed'}):
                    with self.assertRaisesRegex(RuntimeError, 'database identity mismatch'):
                        switcher.switch('rollback', 'operator')
                self.assertEqual(switcher.switch('rollback', 'operator')['gateway']['sha256'], 'old')
                self.assertFalse(rollback.exists())

    def test_finalize_checks_exact_scope_and_preserves_prior_record(self):
        with tempfile.TemporaryDirectory() as directory:
            base=Path(directory)
            rollback=base/'rollback.json'
            accepted='a'*64
            pg={'pid':9}
            db={'schema':14,'lineage':'saved'}
            gateway={'owner':'operator','sha256':accepted}
            state={'phase':'running','gateway':gateway,'build':{'sha256':accepted}}
            record={'owner':'operator','postgres':pg,'database':db,
                    'candidate_sha256':accepted,'prior_build':{'sha256':'old'}}
            original=json.dumps(record).encode()
            rollback.write_bytes(original)
            def checked(resource,state):
                return pg if resource=='postgres' else gateway
            with patch.object(switcher,'ROLLBACK',rollback), patch.object(switcher.profile,'BASE',base), \
                 patch.object(switcher.profile,'marker'), patch.object(switcher.profile,'load',return_value=state), \
                 patch.object(switcher.profile,'checked',side_effect=checked), \
                 patch.object(switcher,'database',return_value=db), patch.object(switcher,'checked_artifact'), \
                 patch.object(switcher.profile,'api_ready',return_value=True):
                with self.assertRaisesRegex(RuntimeError,'digest mismatch'):
                    switcher.finalize('operator','b'*64)
                self.assertTrue(rollback.exists())
                with patch.object(switcher,'database',return_value={'schema':14,'lineage':'drift'}):
                    with self.assertRaisesRegex(RuntimeError,'scope mismatch'):
                        switcher.finalize('operator',accepted)
                result=switcher.finalize('operator',accepted)
                self.assertEqual(Path(result['archived_rollback']).read_bytes(),original)
                self.assertFalse(rollback.exists())
                self.assertTrue((base/'gateway-switch-history'/(result['archived_rollback_sha256']+'.accepted.json')).is_file())


if __name__ == '__main__':
    unittest.main()
