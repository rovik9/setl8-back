"""Guard regressions; no service signals, sockets or database connections."""
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch
spec=importlib.util.spec_from_file_location('dev3000',Path(__file__).resolve().parents[1]/'dev3000.py')
dev=importlib.util.module_from_spec(spec);spec.loader.exec_module(dev)
class Guards(unittest.TestCase):
    def test_unrelated_occupied_port_refused(self):
        with patch.object(dev,'occupied',return_value=True),patch.object(dev,'listeners',return_value={123}):
            with self.assertRaisesRegex(RuntimeError,'unowned port'):dev.checked('gateway',{'gateway':None})
    def test_reused_pid_refused_before_signal(self):
        with patch.object(dev,'process',return_value='different start/command'),patch.object(dev,'listeners',return_value={123}),patch.object(dev.os,'kill')as kill:
            with self.assertRaisesRegex(RuntimeError,'identity changed'):dev.checked('gateway',{'gateway':{'pid':123,'identity':'original'}})
            kill.assert_not_called()
    def test_scheduling_state_is_not_process_identity(self):
        from types import SimpleNamespace
        with patch.object(dev.subprocess,'run',return_value=SimpleNamespace(returncode=0,stdout='Ss Mon Nov 2 00:00:00 2026 /same/executable')):a=dev.process(123)
        with patch.object(dev.subprocess,'run',return_value=SimpleNamespace(returncode=0,stdout='R Mon Nov 2 00:00:00 2026 /same/executable')):b=dev.process(123)
        self.assertEqual(a,b)
        with patch.object(dev.subprocess,'run',return_value=SimpleNamespace(returncode=0,stdout='Z Mon Nov 2 00:00:00 2026 /same/executable')):self.assertIsNone(dev.process(123))
class Freshness(unittest.TestCase):
    def test_changed_added_and_removed_source_fixture(self):
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            p=Path(directory)/'main.rs';p.write_text('accepted source')
            old={'source_sha256':{'main.rs':dev.sha(p)},'migration_sha256':{'0014.sql':'accepted'}}
            self.assertTrue(dev.freshness(old,{'main.rs':dev.sha(p)},{'0014.sql':'accepted'})['fresh'])
            p.write_text('changed source')
            self.assertEqual(dev.freshness(old,{'main.rs':dev.sha(p)},{'0014.sql':'accepted'})['changed_inputs'],['main.rs'])
            self.assertEqual(dev.freshness(old,{}, {'0014.sql':'accepted'})['changed_inputs'],['main.rs'])
            self.assertIn('new.rs',dev.freshness(old,{'main.rs':old['source_sha256']['main.rs'],'new.rs':'new'},{'0014.sql':'accepted'})['changed_inputs'])
    def test_stale_active_refuses_without_process_move(self):
        state={'build':{'source_sha256':{},'migration_sha256':{}}}
        result={'fresh':False,'changed_inputs':['Cargo.lock'],'changed_migrations':[]}
        with patch.object(dev,'freshness',return_value=result),patch.object(dev,'checked',return_value={'pid':123}),patch.object(dev.os,'kill')as kill,patch.object(dev,'run')as run:
            with self.assertRaisesRegex(RuntimeError,'needs_build.*stop only owned'):dev.require_fresh(state)
            kill.assert_not_called();run.assert_not_called()
    def test_stale_stopped_provides_safe_build_command(self):
        result={'fresh':False,'changed_inputs':['crates/gateway/src/lib.rs'],'changed_migrations':[]}
        with patch.object(dev,'freshness',return_value=result),patch.object(dev,'checked',return_value=None):
            with self.assertRaisesRegex(RuntimeError,'needs_build.*dev3000.py build'):dev.require_fresh({'build':{}})
    def test_migration_change_requires_review(self):
        result={'fresh':False,'changed_inputs':['migrations/0014.sql'],'changed_migrations':['0014.sql']}
        with patch.object(dev,'freshness',return_value=result),patch.object(dev,'checked',return_value=None):
            with self.assertRaisesRegex(RuntimeError,'migration_changed_requires_review'):dev.require_fresh({'build':{}})
if __name__=='__main__':unittest.main()
