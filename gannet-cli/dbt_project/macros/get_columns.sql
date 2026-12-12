{# Added by Gannet Observability. The columns written in the project's yml, for the report's Catalog. #}
{% macro get_columns() %}
    {% set relation = ref('gannet', 'dbt_columns') %}
    {%- if gannet.relation_exists(relation) -%}
        {% set query %}
            select parent_unique_id, name, data_type, description from {{ relation }}
        {% endset %}
        {% do return(gannet.agate_to_dicts(run_query(query))) %}
    {%- endif -%}
{% endmacro %}
