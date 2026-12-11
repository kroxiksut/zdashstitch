from pathlib import Path
import json
import sys

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tools'))

from package import build_package  # noqa: E402
from validate import (  # noqa: E402
    assert_valid,
    load,
    migrate_legacy_project,
    ProjectValidationError,
    schema,
    validate_package,
    validate_project,
)


@pytest.mark.parametrize(('filename', 'kind'), [('dashboard-v2.yaml', 'dashboard'), ('page-v2.yaml', 'page')])
def test_typed_project_round_trip_through_data_only_zip(tmp_path, filename, kind):
    source = ROOT / 'examples' / filename
    project = validate_project(source)
    assert project['kind'] == kind
    package = build_package(source, tmp_path / f'{kind}.zip')
    reopened = validate_package(package)
    assert reopened == project
    assert reopened['root'] == project['root']


def test_v5_expanded_graph_rows_round_trip_and_v4_stays_closed(tmp_path):
    import copy
    import shutil
    import yaml

    project = load(ROOT / 'examples/page-v2.yaml')
    rows = project['root']['widgets'][0]['series']
    rows.extend(copy.deepcopy(rows[0]) for _ in range(32))
    project['format'] = 'zdashstitch.project/v4'
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema('project-v4.schema.json'))
    project['format'] = 'zdashstitch.project/v5'
    shutil.copytree(ROOT / 'examples' / 'metrics', tmp_path / 'metrics')
    source = tmp_path / 'expanded.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_project(source) == project
    assert validate_package(build_package(source, tmp_path / 'expanded.zip')) == project


def test_v5_expanded_role_slots_round_trip_and_v4_stays_closed(tmp_path):
    import shutil
    import yaml

    project = load(ROOT / 'examples/page-v2.yaml')
    project['roles']['system_nodes']['slots'] = [f'node-{i}' for i in range(257)]
    project['format'] = 'zdashstitch.project/v4'
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema('project-v4.schema.json'))
    project['format'] = 'zdashstitch.project/v5'
    shutil.copytree(ROOT / 'examples' / 'metrics', tmp_path / 'metrics')
    source = tmp_path / 'expanded-slots.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_project(source) == project
    assert validate_package(build_package(source, tmp_path / 'expanded-slots.zip')) == project


def test_v5_expanded_role_count_round_trip_and_v4_stays_closed(tmp_path):
    import copy
    import shutil
    import yaml

    project = load(ROOT / 'examples/page-v2.yaml')
    role = project['roles']['system_nodes']
    project['roles'].update({f'role-{i}': copy.deepcopy(role) for i in range(64)})
    project['format'] = 'zdashstitch.project/v4'
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema('project-v4.schema.json'))
    project['format'] = 'zdashstitch.project/v5'
    shutil.copytree(ROOT / 'examples' / 'metrics', tmp_path / 'metrics')
    source = tmp_path / 'expanded-roles.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_project(source) == project
    assert validate_package(build_package(source, tmp_path / 'expanded-roles.zip')) == project


def test_v5_expanded_catalogs_require_exact_manifest(tmp_path):
    import copy
    import shutil
    import zipfile
    import yaml

    project = load(ROOT / 'examples/page-v2.yaml')
    shutil.copytree(ROOT / 'examples' / 'metrics', tmp_path / 'metrics')
    original = load(ROOT / 'examples/metrics/linux.yaml')
    for i in range(32):
        catalog_id = f'catalog-{i}'
        catalog = copy.deepcopy(original)
        catalog['catalog_id'] = catalog_id
        (tmp_path / 'metrics' / f'{catalog_id}.yaml').write_text(yaml.safe_dump(catalog), encoding='utf8')
        project['catalogs'].append({'id': catalog_id, 'file': f'metrics/{catalog_id}.yaml'})
    project['format'] = 'zdashstitch.project/v4'
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema('project-v4.schema.json'))
    project['format'] = 'zdashstitch.project/v5'
    source = tmp_path / 'expanded-catalogs.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    package = build_package(source, tmp_path / 'expanded-catalogs.zip')
    assert validate_package(package) == project
    duplicate = tmp_path / 'duplicate-catalog.zip'
    shutil.copyfile(package, duplicate)
    with zipfile.ZipFile(duplicate, 'a') as archive:
        with pytest.warns(UserWarning, match='Duplicate name'):
            archive.writestr('metrics/catalog-0.yaml', 'duplicate')
    with pytest.raises(ValueError):
        validate_package(duplicate)
    with zipfile.ZipFile(package, 'a') as archive:
        archive.writestr('metrics/extra.yaml', 'unlisted')
    with pytest.raises(ValueError, match='manifest'):
        validate_package(package)


@pytest.mark.parametrize('auto_start', [True, False])
def test_v3_dashboard_rotation_round_trips_and_v2_rejects_it(tmp_path, auto_start):
    import yaml
    project = validate_project(ROOT / 'examples/dashboard-v3.yaml')
    project['root']['rotation']['auto_start'] = auto_start
    source = tmp_path / 'rotation.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_package(build_package(source, tmp_path / 'rotation.zip')) == project
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema('project-v2.schema.json'))
    project['format'] = 'zdashstitch.project/v2'
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema('project-v2.schema.json'))


@pytest.mark.parametrize('rotation', [None, {'auto_start': 'false', 'display_period': 120},
    {'auto_start': False, 'display_period': 121}, {'auto_start': False, 'display_period': 120.0},
    {'auto_start': False, 'display_period': 120, 'additional': 1}])
def test_v3_rejects_malformed_rotation(tmp_path, rotation):
    import yaml
    project = load(ROOT / 'examples/dashboard-v3.yaml')
    project['root']['rotation'] = rotation
    source = tmp_path / 'rotation.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    with pytest.raises(ProjectValidationError) as failure:
        validate_project(source)
    assert failure.value.code == 'dashboard_rotation'


@pytest.mark.parametrize('period', [0, 10, 30, 60, 120, 600, 1800, 3600])
def test_v4_page_display_period_round_trips_in_both_roots(tmp_path, period):
    import yaml

    project = load(ROOT / 'examples/page-v4.yaml')
    project['root']['display_period'] = period
    for kind in ['page', 'dashboard']:
        if kind == 'dashboard':
            page = project['root']
            project['kind'] = kind
            project['root'] = {
                'id': 'panel', 'name': 'Panel', 'kind': 'global',
                'pages': [{'id': 'legacy', 'name': 'Old page', 'widgets': []}, page],
            }
        source = tmp_path / f'{kind}.yaml'
        source.write_text(yaml.safe_dump(project), encoding='utf8')
        assert validate_project(source) == project
        assert validate_package(build_package(source, tmp_path / f'{kind}.zip')) == project


@pytest.mark.parametrize('period', [None, False, '60', 60.0, -1, 15, 3601])
def test_v4_rejects_invalid_page_display_period(tmp_path, period):
    import yaml

    project = load(ROOT / 'examples/page-v4.yaml')
    project['root']['display_period'] = period
    source = tmp_path / 'period.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    with pytest.raises(ProjectValidationError) as failure:
        validate_project(source)
    assert failure.value.code == 'page_display_period'


@pytest.mark.parametrize(('file', 'version'), [
    ('db-pilot.yaml', 1), ('page-v2.yaml', 2), ('dashboard-v3.yaml', 3),
])
def test_old_schemas_reject_explicit_page_display_period(file, version):
    project = load(ROOT / 'examples' / file)
    page = (
        project['dashboards'][0]['pages'][0] if version == 1
        else project['root'] if version == 2
        else project['root']['pages'][0]
    )
    page['display_period'] = 0
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema(f'project-v{version}.schema.json'))


@pytest.mark.parametrize('filename', ['clock-page-v2.yaml', 'global-view-v2.yaml'])
def test_generic_zabbix_widgets_and_empty_bindings_round_trip(tmp_path, filename):
    source = ROOT / 'examples' / filename
    project = validate_project(source)
    assert project['catalogs'] == []
    assert project['roles'] == {}
    package = build_package(source, tmp_path / f'{source.stem}.zip')
    assert validate_package(package) == project


def test_unknown_widget_and_field_type_are_preserved_with_markers(tmp_path):
    source = ROOT / 'fixtures/formats/v2/positive/unknown-widget.yaml'
    project = validate_project(source)
    widget = project['root']['widgets'][0]
    assert widget['registry_state'] == 'unknown'
    assert widget['fields'][1]['field_type'] == 42
    assert widget['fields'][1]['registry_state'] == 'unknown'
    assert validate_package(build_package(source, tmp_path / 'unknown.zip')) == project


def test_dynamic_patterns_round_trip_and_require_a_declared_role(tmp_path):
    source = ROOT / 'fixtures/formats/v2/positive/dynamic-pattern.yaml'
    project = validate_project(source)
    assert validate_package(build_package(source, tmp_path / 'pattern.zip')) == project
    invalid = load(source)
    invalid['roles'] = {}
    broken = tmp_path / 'missing-role.yaml'
    import yaml
    broken.write_text(yaml.safe_dump(invalid), encoding='utf8')
    with pytest.raises(ProjectValidationError) as failure:
        validate_project(broken)
    assert failure.value.code == 'unknown_role'
    invalid = load(source)
    invalid['root']['widgets'][0]['fields'][0]['field_type'] = 0
    broken.write_text(yaml.safe_dump(invalid), encoding='utf8')
    with pytest.raises(ProjectValidationError) as failure:
        validate_project(broken)
    assert failure.value.code == 'widget_field_value_kind'
    invalid = load(source)
    invalid['root']['widgets'][0]['fields'][0]['name'] = 'reference'
    broken.write_text(yaml.safe_dump(invalid), encoding='utf8')
    with pytest.raises(ProjectValidationError) as failure:
        validate_project(broken)
    assert failure.value.code == 'widget_pattern_field'


def test_page_source_provenance_is_not_target_intent():
    page = validate_project(ROOT / 'examples/page-v2.yaml')
    assert page['provenance']['source_dashboard_id'] == 'db-pilot'
    assert not any(key.startswith('target') for key in page)


def test_lld_instance_requires_prototype_and_round_trips(tmp_path):
    import yaml
    project = load(ROOT / 'examples/page-v2.yaml')
    catalog = load(ROOT / 'examples/metrics/linux.yaml')
    catalog['metrics'][0]['origin'] = 'lld_prototype'
    metric = catalog['metrics'][0]['id']
    project['roles'] = {'system_nodes': {'cardinality': 'one'}}
    project['root']['widgets'] = [{'id': 'lld-widget', 'type': 'zabbix', 'widget_type': 'item', 'name': 'Value', 'registry_state': 'known', 'layout': {'mode': 'auto', 'w': 12, 'h': 4}, 'fields': [{'name': 'itemid.0', 'field_type': 4, 'registry_state': 'known', 'value': {'kind': 'lld_instance', 'catalog': 'linux', 'metric': metric, 'hosts': {'role': 'system_nodes', 'selection': 'one'}, 'source_key': 'example[one]'}}]}]
    (tmp_path / 'metrics').mkdir()
    catalog_path = tmp_path / 'metrics/linux.yaml'
    catalog_path.write_text(yaml.safe_dump(catalog), encoding='utf8')
    source = tmp_path / 'page.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_package(build_package(source, tmp_path / 'lld.zip')) == validate_project(source)
    catalog['metrics'][0]['origin'] = 'template_item'
    catalog_path.write_text(yaml.safe_dump(catalog), encoding='utf8')
    with pytest.raises(ProjectValidationError) as failure:
        validate_project(source)
    assert failure.value.code == 'widget_lld_prototype'


def test_explicit_legacy_migration_selects_one_dashboard_or_page():
    legacy = load(ROOT / 'examples/db-pilot.yaml')
    dashboard = migrate_legacy_project(legacy, 'dashboard', 'db-pilot')
    assert dashboard['kind'] == 'dashboard'
    assert dashboard['root']['id'] == 'db-pilot'
    page = migrate_legacy_project(legacy, 'page', 'db-pilot', 'clickhouse')
    assert page['kind'] == 'page'
    assert page['root']['id'] == 'clickhouse'
    assert page['provenance']['source_dashboard_id'] == 'db-pilot'
    assert 'target_dashboard_id' not in page


def test_legacy_migration_never_guesses_a_missing_root():
    legacy = load(ROOT / 'examples/db-pilot.yaml')
    with pytest.raises(ValueError, match='legacy_root_not_found'):
        migrate_legacy_project(legacy, 'dashboard', 'missing-dashboard')
    with pytest.raises(ValueError, match='legacy_selection'):
        migrate_legacy_project(legacy, 'page', 'db-pilot')


def test_v2_dashboard_accepts_fifty_pages_and_v1_keeps_thirty_two(tmp_path):
    source = ROOT / 'fixtures/formats/v2/positive/fifty-pages.yaml'
    project = validate_project(source)
    assert len(project['root']['pages']) == 50
    assert validate_package(build_package(source, tmp_path / 'fifty.zip')) == project
    too_many = load(ROOT / 'fixtures/formats/v2/negative/too-many-pages.yaml')
    assert len(too_many['root']['pages']) == 51
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(too_many, schema('project-v2.schema.json'))
    legacy = load(ROOT / 'examples/db-pilot.yaml')
    pages = legacy['dashboards'][0]['pages']
    pages.extend(
        {'id': f'extra-page-{number:02d}', 'name': f'Page {number}', 'widgets': []}
        for number in range(1, 33 - len(pages) + 1)
    )
    assert len(pages) == 33
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(legacy, schema('project-v1.schema.json'))


@pytest.mark.parametrize('filename', ['unknown-kind.yaml', 'target-intent.yaml'])
def test_unknown_kind_and_target_intent_are_rejected(filename):
    document = load(ROOT / 'fixtures/formats/v2/negative' / filename)
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(document, schema('project-v2.schema.json'))


def test_shared_v2_negative_cases_have_stable_codes(tmp_path):
    fixture_root = ROOT / 'fixtures/formats/v2'
    cases = json.loads((fixture_root / 'negative-cases.json').read_text('utf8'))
    observed = {}
    for case in cases:
        with pytest.raises(ProjectValidationError) as failure:
            if case['type'] == 'document':
                validate_project(fixture_root / case['file'])
            else:
                package = build_package(ROOT / case['source'], tmp_path / f"{case['name']}.zip")
                expected = (
                    'zdashstitch.project/v1'
                    if case['reader'] == 'v1'
                    else 'zdashstitch.project/v2'
                )
                validate_package(package, expected_format=expected)
        observed[case['name']] = failure.value.code
    assert observed == {case['name']: case['code'] for case in cases}
