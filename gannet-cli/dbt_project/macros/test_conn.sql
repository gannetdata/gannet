{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro test_conn() %}
    {% do return([target.type, adapter.dispatch('test_conn', 'gannet_cli')()]) %}
{%- endmacro %}

{% macro default__test_conn() %}
    {% set gannet_database, gannet_schema = gannet.get_package_database_and_schema() %}
    {% set gannet_model_relation = api.Relation.create(gannet_database, gannet_schema, "dbt_models") %}
    {% set query %}
        {% if gannet.is_tsql() %}
        select top 10 * from {{ gannet_model_relation }}
        {% else %}
        select * from {{ gannet_model_relation }} limit 10
        {% endif %}
    {% endset %}
    {% do gannet.run_query(query) %}
{% endmacro %}

{% macro snowflake__test_conn() %}
    {% set current_warehouse_query %}
        select current_warehouse() as current_warehouse
    {% endset %}
    {% set current_warehouse = gannet.agate_to_dicts(gannet.run_query(current_warehouse_query))[0].get("current_warehouse") %}
    {% if not current_warehouse %}
        {{ exceptions.raise_compiler_error("Could not access current warehouse. Permission is missing.") }}
    {% endif %}
    {% do gannet_cli.default__test_conn() %}
{% endmacro %}
