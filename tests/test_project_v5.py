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
    ProjectValidationError,
    schema,
    validate_package,
    validate_project,
)


@pytest.mark.parametrize(('filename', 'kind'), [('dashboard-v5.yaml', 'dashboard'), ('page-v5.yaml', 'page')])
def test_typed_project_round_trip_through_data_only_zip(tmp_path, filename, kind):
    source = ROOT / 'examples' / filename
    project = validate_project(source)
    assert project['kind'] == kind
    package = build_package(source, tmp_path / f'{kind}.zip')
    reopened = validate_package(package)
    assert reopened == project
    assert reopened['root'] == project['root']


def test_v5_expanded_graph_rows_round_trip(tmp_path):
    import copy
    import shutil
    import yaml

    project = load(ROOT / 'examples/page-v5.yaml')
    rows = project['root']['widgets'][0]['series']
    rows.extend(copy.deepcopy(rows[0]) for _ in range(32))
    shutil.copytree(ROOT / 'examples' / 'metrics', tmp_path / 'metrics')
    source = tmp_path / 'expanded.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_project(source) == project
    assert validate_package(build_package(source, tmp_path / 'expanded.zip')) == project


def test_v5_expanded_role_slots_round_trip(tmp_path):
    import shutil
    import yaml

    project = load(ROOT / 'examples/page-v5.yaml')
    project['roles']['system_nodes']['slots'] = [f'node-{i}' for i in range(257)]
    shutil.copytree(ROOT / 'examples' / 'metrics', tmp_path / 'metrics')
    source = tmp_path / 'expanded-slots.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_project(source) == project
    assert validate_package(build_package(source, tmp_path / 'expanded-slots.zip')) == project


def test_v5_expanded_role_count_round_trip(tmp_path):
    import copy
    import shutil
    import yaml

    project = load(ROOT / 'examples/page-v5.yaml')
    role = project['roles']['system_nodes']
    project['roles'].update({f'role-{i}': copy.deepcopy(role) for i in range(64)})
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

    project = load(ROOT / 'examples/page-v5.yaml')
    shutil.copytree(ROOT / 'examples' / 'metrics', tmp_path / 'metrics')
    original = load(ROOT / 'examples/metrics/linux.yaml')
    for i in range(32):
        catalog_id = f'catalog-{i}'
        catalog = copy.deepcopy(original)
        catalog['catalog_id'] = catalog_id
        (tmp_path / 'metrics' / f'{catalog_id}.yaml').write_text(yaml.safe_dump(catalog), encoding='utf8')
        project['catalogs'].append({'id': catalog_id, 'file': f'metrics/{catalog_id}.yaml'})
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
def test_dashboard_rotation_round_trips(tmp_path, auto_start):
    import yaml
    project = validate_project(ROOT / 'examples/dashboard-rotation-v5.yaml')
    project['root']['rotation']['auto_start'] = auto_start
    source = tmp_path / 'rotation.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_package(build_package(source, tmp_path / 'rotation.zip')) == project


@pytest.mark.parametrize('rotation', [None, {'auto_start': 'false', 'display_period': 120},
    {'auto_start': False, 'display_period': 121}, {'auto_start': False, 'display_period': 120.0},
    {'auto_start': False, 'display_period': 120, 'additional': 1}])
def test_rejects_malformed_rotation(tmp_path, rotation):
    import yaml
    project = load(ROOT / 'examples/dashboard-rotation-v5.yaml')
    project['root']['rotation'] = rotation
    source = tmp_path / 'rotation.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    with pytest.raises(ProjectValidationError) as failure:
        validate_project(source)
    assert failure.value.code == 'dashboard_rotation'


@pytest.mark.parametrize('period', [0, 10, 30, 60, 120, 600, 1800, 3600])
def test_page_display_period_round_trips_in_both_roots(tmp_path, period):
    import yaml

    project = load(ROOT / 'examples/clock-page-v5.yaml')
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
def test_rejects_invalid_page_display_period(tmp_path, period):
    import yaml

    project = load(ROOT / 'examples/page-v5.yaml')
    project['root']['display_period'] = period
    source = tmp_path / 'period.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    with pytest.raises(ProjectValidationError) as failure:
        validate_project(source)
    assert failure.value.code == 'page_display_period'


@pytest.mark.parametrize('relative_path', [
    'fixtures/formats/v1/legacy-db-pilot.yaml',
    'fixtures/formats/legacy/page-v2.yaml',
    'fixtures/formats/legacy/dashboard-v3.yaml',
    'fixtures/formats/legacy/page-v4.yaml',
])
def test_experimental_projects_are_rejected_as_yaml_and_zip(tmp_path, relative_path):
    import zipfile

    source = ROOT / relative_path
    package = tmp_path / 'legacy.zip'
    with zipfile.ZipFile(package, 'w') as archive:
        archive.write(source, 'project.yaml')
    for validate, path in [(validate_project, source), (validate_package, package)]:
        with pytest.raises(ProjectValidationError) as failure:
            validate(path)
        assert failure.value.code == 'project_format'


def test_old_projects_cannot_be_exported(tmp_path):
    source = ROOT / 'fixtures/formats/legacy/page-v2.yaml'
    destination = tmp_path / 'old.zip'
    with pytest.raises(ProjectValidationError) as failure:
        build_package(source, destination)
    assert failure.value.code == 'project_format'
    assert not destination.exists()


@pytest.mark.parametrize('filename', ['clock-page-v5.yaml', 'global-view-v5.yaml'])
def test_generic_zabbix_widgets_and_empty_bindings_round_trip(tmp_path, filename):
    source = ROOT / 'examples' / filename
    project = validate_project(source)
    assert project['catalogs'] == []
    assert project['roles'] == {}
    package = build_package(source, tmp_path / f'{source.stem}.zip')
    assert validate_package(package) == project


def test_empty_page_name_round_trips_without_loosening_dashboard_name(tmp_path):
    import yaml

    project = load(ROOT / 'examples/dashboard-v5.yaml')
    project['root']['pages'][0]['name'] = ''
    (tmp_path / 'metrics').mkdir()
    for catalog in project['catalogs']:
        (tmp_path / catalog['file']).write_bytes((ROOT / 'examples' / catalog['file']).read_bytes())
    source = tmp_path / 'nameless.yaml'
    source.write_text(yaml.safe_dump(project), encoding='utf8')
    assert validate_project(source) == project
    assert validate_package(build_package(source, tmp_path / 'nameless.zip')) == project
    project['root']['name'] = ''
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema('project-v5.schema.json'))


def test_hidden_header_round_trips_through_yaml_and_zip(tmp_path):
    source = ROOT / 'fixtures/formats/v5/positive/hidden-header.yaml'
    project = validate_project(source)
    assert project['root']['widgets'][0]['header'] == 'hidden'
    assert validate_package(build_package(source, tmp_path / 'hidden-header.zip')) == project
    standard = validate_project(ROOT / 'examples/clock-page-v5.yaml')
    assert 'header' not in standard['root']['widgets'][0]


@pytest.mark.parametrize('header', [None, 'visible', '', 1, True])
def test_generic_zabbix_widget_rejects_other_header_values(header):
    project = load(ROOT / 'examples/clock-page-v5.yaml')
    project['root']['widgets'][0]['header'] = header
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(project, schema('project-v5.schema.json'))


def test_typed_graph_and_item_value_reject_header():
    project = load(ROOT / 'examples/db-pilot.yaml')
    widgets = [widget for page in project['root']['pages'] for widget in page['widgets']]
    for widget_type in ['graph', 'item_value']:
        widget = next(widget for widget in widgets if widget['type'] == widget_type)
        widget['header'] = 'hidden'
        with pytest.raises(ValueError, match='Schema'):
            assert_valid(project, schema('project-v5.schema.json'))
        del widget['header']


def test_unknown_widget_and_field_type_are_preserved_with_markers(tmp_path):
    source = ROOT / 'fixtures/formats/v5/positive/unknown-widget.yaml'
    project = validate_project(source)
    widget = project['root']['widgets'][0]
    assert widget['registry_state'] == 'unknown'
    assert widget['fields'][1]['field_type'] == 42
    assert widget['fields'][1]['registry_state'] == 'unknown'
    assert validate_package(build_package(source, tmp_path / 'unknown.zip')) == project


def test_dynamic_patterns_round_trip_and_require_a_declared_role(tmp_path):
    source = ROOT / 'fixtures/formats/v5/positive/dynamic-pattern.yaml'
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
    page = validate_project(ROOT / 'examples/page-v5.yaml')
    assert page['provenance']['source_dashboard_id'] == 'db-pilot'
    assert not any(key.startswith('target') for key in page)


def test_lld_instance_requires_prototype_and_round_trips(tmp_path):
    import yaml
    project = load(ROOT / 'examples/page-v5.yaml')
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


def test_dashboard_accepts_fifty_pages(tmp_path):
    source = ROOT / 'fixtures/formats/v5/positive/fifty-pages.yaml'
    project = validate_project(source)
    assert len(project['root']['pages']) == 50
    assert validate_package(build_package(source, tmp_path / 'fifty.zip')) == project
    too_many = load(ROOT / 'fixtures/formats/v5/negative/too-many-pages.yaml')
    assert len(too_many['root']['pages']) == 51
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(too_many, schema('project-v5.schema.json'))


@pytest.mark.parametrize('filename', ['unknown-kind.yaml', 'target-intent.yaml'])
def test_unknown_kind_and_target_intent_are_rejected(filename):
    document = load(ROOT / 'fixtures/formats/v5/negative' / filename)
    with pytest.raises(ValueError, match='Schema'):
        assert_valid(document, schema('project-v5.schema.json'))


def test_shared_negative_cases_have_stable_codes():
    fixture_root = ROOT / 'fixtures/formats/v5'
    cases = json.loads((fixture_root / 'negative-cases.json').read_text('utf8'))
    observed = {}
    for case in cases:
        with pytest.raises(ProjectValidationError) as failure:
            validate_project(fixture_root / case['file'])
        observed[case['name']] = failure.value.code
    assert observed == {case['name']: case['code'] for case in cases}
